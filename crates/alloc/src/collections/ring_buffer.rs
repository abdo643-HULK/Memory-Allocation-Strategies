use saga_core::{
	fmt::Debug,
	marker::PhantomData,
	mem::MaybeUninit,
	ops::{Index, IndexMut, Range, RangeBounds},
	ptr::{self, NonNull},
};

use saga_core::clone::CloneToUninit;

use crate::{AllocError, Global, boxed::Box, slice};

pub type CircularBuffer<T, A> = RingBuffer<T, A>;
pub type DoubleEndedCircularBuffer<T, A> = DoubleEndedRingBuffer<T, A>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrowthStrategy {
	None,
	Allow,
}

// https://sites.google.com/view/algobytheroyakash/data-structures/ring-buffer
pub struct RingBuffer<T, A: crate::Allocator = Global> {
	inner: DoubleEndedRingBuffer<T, A>,
}

impl<T, A: crate::Allocator> RingBuffer<T, A> {
	pub fn new_in(size: usize, alloc: A) -> Result<Self, AllocError> {
		DoubleEndedRingBuffer::new_in(size, alloc).map(|inner| Self { inner })
	}
}

impl<T, A: crate::Allocator> RingBuffer<T, A> {
	#[inline(always)]
	pub const fn allocator(&self) -> &A { self.inner.allocator() }

	#[inline(always)]
	pub const fn capacity(&self) -> usize { self.inner.capacity() }

	#[inline(always)]
	pub const fn len(&self) -> usize { self.inner.len() }

	#[inline(always)]
	pub const fn available(&self) -> usize { self.inner.available() }

	#[inline(always)]
	pub const fn is_empty(&self) -> bool { self.inner.is_empty() }

	#[inline(always)]
	pub const fn is_full(&self) -> bool { self.inner.is_full() }

	#[inline(always)]
	pub const fn read_index(&self) -> usize { self.inner.read_index }

	#[inline(always)]
	pub const unsafe fn set_read_index(&mut self, index: usize) { self.inner.read_index = index; }

	#[inline(always)]
	pub const fn write_index(&self) -> usize { self.inner.write_index }

	#[inline(always)]
	pub const unsafe fn set_write_index(&mut self, index: usize) { self.inner.write_index = index; }

	#[inline]
	#[doc(alias = "peek_front")]
	pub fn front(&self) -> Option<&T> { self.inner.front() }

	#[inline]
	#[doc(alias = "peek_back")]
	pub fn back(&self) -> Option<&T> { self.inner.back() }

	#[inline]
	#[doc(alias = "enqueue, put")]
	pub fn push(&mut self, value: T) { self.inner.push_back(value) }

	#[inline]
	pub fn try_push(&mut self, value: T) -> Result<(), T> { self.inner.try_push_back(value) }

	#[inline]
	#[doc(alias = "dequeue, get")]
	pub fn pop(&mut self) -> Option<T> { self.inner.pop_front() }

	#[inline]
	pub fn get(&self, index: usize) -> Option<&T> { self.inner.get(index) }

	#[inline]
	pub fn get_mut(&mut self, index: usize) -> Option<&mut T> { self.inner.get_mut(index) }

	#[inline(always)]
	pub unsafe fn get_unchecked(&self, index: usize) -> &MaybeUninit<T> { unsafe { self.inner.get_unchecked(index) } }

	#[inline(always)]
	pub unsafe fn get_unchecked_mut(&mut self, index: usize) -> &mut MaybeUninit<T> {
		unsafe { self.inner.get_unchecked_mut(index) }
	}

	pub fn clear(&mut self) { self.inner.clear() }

	pub fn iter(&self) -> iter::Iter<'_, T, A> { self.inner.iter() }

	pub fn iter_mut(&mut self) -> iter::IterMut<'_, T> { self.inner.iter_mut() }

	pub fn iter_all(&self) -> iter::IterAll<'_, T, A> { self.inner.iter_all() }

	// The `range` is calculated as an offset from the `read_index`
	pub fn drain<R>(&mut self, range: R) -> iter::Drain<'_, T, A>
	where
		R: RangeBounds<usize>,
	{
		self.inner.drain(range)
	}
}

impl<T> Index<usize> for RingBuffer<T> {
	type Output = T;

	fn index(&self, index: usize) -> &Self::Output { self.get(index).expect("index out of bounds") }
}

impl<T> IndexMut<usize> for RingBuffer<T> {
	fn index_mut(&mut self, index: usize) -> &mut Self::Output { self.get_mut(index).expect("index out of bounds") }
}

impl<T, A: crate::Allocator> Extend<T> for RingBuffer<T, A> {
	#[inline]
	fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) { self.inner.extend(iter) }
}

/// [EASTL](https://github.com/electronicarts/EASTL) uses iterators to implement their version of a ring buffer, but this doesn't work currently in rust since `slice::IterMut::as_mut_slice` is still unstable.
/// So we can't modify the slice while holding the iterator.
pub struct DoubleEndedRingBuffer<T, A: crate::Allocator = Global> {
	// The raw pointer to the buffer
	buffer: Box<[MaybeUninit<T>], A>,
	// The read index
	read_index: usize,
	// The write index
	write_index: usize,
}

impl<T, A: crate::Allocator> DoubleEndedRingBuffer<T, A> {
	pub fn new(size: usize) -> Result<Self, AllocError>
	where
		A: Default,
	{
		Self::new_in(size, A::default())
	}

	pub fn new_in(size: usize, alloc: A) -> Result<Self, AllocError> {
		assert!(size.is_power_of_two(), "Size must be a power of two");

		Ok(Self {
			buffer: Box::new_uninit_slice_in(size, alloc),
			read_index: 0,
			write_index: 0,
		})
	}
}

impl<T, A: crate::Allocator> Drop for DoubleEndedRingBuffer<T, A> {
	fn drop(&mut self) {
		// TODO: Test if clear or drain is faster
		self.clear();
	}
}

impl<T, A: crate::Allocator> DoubleEndedRingBuffer<T, A> {
	#[inline(always)]
	pub const fn allocator(&self) -> &A { Box::allocator(&self.buffer) }

	#[inline(always)]
	pub const fn front_index(&self) -> usize { self.read_index }

	#[inline(always)]
	pub const fn back_index(&self) -> usize { self.write_index }

	#[inline(always)]
	pub const fn capacity(&self) -> usize { self.buffer.len() }

	#[inline(always)]
	pub const fn len(&self) -> usize {
		// NOTE: This only works because the size is a power of two
		// self.back_index - self.front_index
		self.write_index.wrapping_sub(self.read_index)
	}

	#[inline(always)]
	pub const fn available(&self) -> usize { self.capacity() - self.len() }

	#[inline(always)]
	pub const fn is_empty(&self) -> bool { self.write_index == self.read_index }

	#[inline(always)]
	pub const fn is_full(&self) -> bool { self.write_index == (self.read_index.wrapping_add(self.capacity())) }

	#[inline(always)]
	pub fn front(&self) -> Option<&T> {
		if self.is_empty() {
			return None;
		}

		// SAFETY: `size` is non-zero; front element is guaranteed to be initialized
		Some(unsafe { self.front_maybe_uninit().assume_init_ref() })
	}

	#[inline(always)]
	pub fn front_mut(&mut self) -> Option<&mut T> {
		if self.is_empty() {
			return None;
		}

		// SAFETY: `size` is non-zero; front element is guaranteed to be initialized
		Some(unsafe { self.front_maybe_uninit_mut().assume_init_mut() })
	}

	#[inline(always)]
	pub fn back(&self) -> Option<&T> {
		if self.is_empty() {
			return None;
		}

		// SAFETY: `size` is non-zero; back element is guaranteed to be initialized
		Some(unsafe { self.back_maybe_uninit().assume_init_ref() })
	}

	#[inline(always)]
	pub fn back_mut(&mut self) -> Option<&mut T> {
		if self.is_empty() {
			return None;
		}

		// SAFETY: `size` is non-zero; back element is guaranteed to be initialized
		Some(unsafe { self.back_maybe_uninit_mut().assume_init_mut() })
	}

	#[inline]
	pub fn push_back(&mut self, value: T) {
		match self.is_full() {
			true => {
				if self.is_empty() {
					return;
				}

				drop(core::mem::replace(
					unsafe { self.front_maybe_uninit_mut().assume_init_mut() },
					value,
				));
				self.read_index = self.read_index.wrapping_add(1);
			},
			false => {
				self.write_index = self.write_index.wrapping_add(1);
				self.back_maybe_uninit_mut().write(value);
			},
		}
	}

	#[inline]
	pub fn try_push_back(&mut self, value: T) -> Result<(), T> {
		match self.is_full() {
			true => Err(value),
			false => {
				self.push_back(value);
				Ok(())
			},
		}
	}

	#[inline]
	pub fn push_front(&mut self, value: T) {
		match self.is_full() {
			true => {
				if self.is_empty() {
					return;
				}

				drop(core::mem::replace(
					unsafe { self.back_maybe_uninit_mut().assume_init_mut() },
					value,
				));
				self.write_index = self.write_index.wrapping_sub(1);
			},
			false => {
				self.read_index = self.read_index.wrapping_sub(1);
				self.front_maybe_uninit_mut().write(value);
			},
		}
	}

	pub fn try_push_front(&mut self, value: T) -> Result<(), T> {
		match self.is_full() {
			true => Err(value),
			false => {
				self.push_front(value);
				Ok(())
			},
		}
	}

	#[inline]
	pub fn pop_front(&mut self) -> Option<T> {
		if self.is_empty() {
			return None;
		}

		let front = unsafe { self.front_maybe_uninit().assume_init_read() };
		self.read_index = self.read_index.wrapping_add(1);

		Some(front)
	}

	#[inline]
	pub fn pop_back(&mut self) -> Option<T> {
		if self.is_empty() {
			return None;
		}

		let back = unsafe { self.back_maybe_uninit().assume_init_read() };
		self.write_index = self.write_index.wrapping_sub(1);

		Some(back)
	}

	#[inline]
	pub fn get(&self, index: usize) -> Option<&T> {
		if index >= self.len() || self.is_empty() {
			return None;
		}

		let virtual_index = (self.read_index + index) & (self.capacity() - 1);
		Some(unsafe { self.get_unchecked(virtual_index).assume_init_ref() })
	}

	#[inline]
	pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
		if index >= self.len() || self.is_empty() {
			return None;
		}

		let virtual_index = (self.read_index + index) & (self.capacity() - 1);
		Some(unsafe { self.get_unchecked_mut(virtual_index).assume_init_mut() })
	}

	/// In comparison to [`Self::get`] this doesn't offset using the `read_index`
	///
	/// # Safety
	///
	/// - The caller must ensure that the index is within bounds.
	#[inline(always)]
	pub unsafe fn get_unchecked(&self, index: usize) -> &MaybeUninit<T> { unsafe { self.buffer.get_unchecked(index) } }

	/// In comparison to [`Self::get_mut`] this doesn't offset using the `read_index`
	///
	/// # Safety
	///
	/// - The caller must ensure that the index is within bounds
	#[inline(always)]
	pub unsafe fn get_unchecked_mut(&mut self, index: usize) -> &mut MaybeUninit<T> {
		unsafe { self.buffer.get_unchecked_mut(index) }
	}

	#[inline]
	pub fn clear(&mut self) {
		let count = match self.is_empty() {
			true => 0,
			false if self.is_full() => {
				// SAFETY: We *only* drop the values but leave deallocation to the `Box`
				// This is a temporary solution, a better way would be to make the field use `ManuallyDrop`
				// but because we have to go through `Deref` to access the field, all const methods
				// would be have to be non-const
				unsafe {
					NonNull::slice_from_raw_parts(Box::as_non_null(&mut self.buffer).cast::<T>(), self.buffer.len())
						.drop_in_place()
				};

				self.len()
			},
			_ => {
				let front = virtual_index(self.read_index, self.capacity());
				let back = virtual_index(self.write_index, self.capacity());

				if front < back {
					// Single contiguous slice [front, back)
					// SAFETY: We *only* drop the values but leave deallocation to the `Box`
					unsafe {
						let ptr = Box::as_non_null(&mut self.buffer).cast::<T>().as_ptr().add(front);
						ptr::drop_in_place(core::slice::from_raw_parts_mut(ptr, back - front));
					}
				} else {
					// Two slices: [front, capacity) and [0, back)
					unsafe {
						let ptr = Box::as_non_null(&mut self.buffer).cast::<T>().as_ptr().add(front);
						ptr::drop_in_place(core::slice::from_raw_parts_mut(ptr, self.capacity() - front));
						let ptr = Box::as_non_null(&mut self.buffer).cast::<T>().as_ptr();
						ptr::drop_in_place(core::slice::from_raw_parts_mut(ptr, back));
					}
				}

				self.len()
			},
		};

		self.read_index = self.read_index.wrapping_add(count);
		self.write_index = self.write_index.wrapping_add(count);
	}

	#[inline(always)]
	pub const fn iter(&self) -> iter::Iter<'_, T, A> { iter::Iter::new(self) }

	#[inline(always)]
	pub const fn iter_mut(&mut self) -> iter::IterMut<'_, T> { iter::IterMut::new(self) }

	#[inline(always)]
	pub const fn iter_all(&self) -> iter::IterAll<'_, T, A> { iter::IterAll::new(self) }

	/// The `range` is calculated as an offset from the `read_index`
	#[inline]
	pub fn drain<R>(&mut self, range: R) -> iter::Drain<'_, T, A>
	where
		R: RangeBounds<usize>,
	{
		// Memory safety
		//
		// When the Drain is first created, it shortens the length of
		// the source vector to make sure no uninitialized or moved-from elements
		// are accessible at all if the Drain's destructor never gets to run.
		//
		// Drain will ptr::read out the values to remove.
		// When finished, remaining tail of the vec is copied back to cover
		// the hole, and the vector length is restored to the new length.
		//
		let len = self.len();
		let Range { start, end } = saga_core::slice::range(range, ..len);

		assert!(start <= end, "start must be less than or equal to end");
		assert!(start <= len && end <= len, "range out of bounds");
		assert!(end - start <= len, "range out of bounds");

		iter::Drain {
			rb: self,
			phantom: PhantomData,
		}
	}

	#[inline]
	fn front_maybe_uninit_mut(&mut self) -> &mut MaybeUninit<T> {
		debug_assert!(!self.is_empty(), "empty buffer");
		let front = virtual_index(self.read_index, self.capacity());
		debug_assert!(front < self.capacity(), "start out-of-bounds");
		&mut self.buffer[front]
	}

	#[inline]
	fn front_maybe_uninit(&self) -> &MaybeUninit<T> {
		debug_assert!(!self.is_empty(), "empty buffer");
		debug_assert!(self.len() <= self.capacity(), "size out-of-bounds");
		let front = virtual_index(self.read_index, self.capacity());
		debug_assert!(front < self.capacity(), "start out-of-bounds");
		&self.buffer[front]
	}

	#[inline]
	fn back_maybe_uninit(&self) -> &MaybeUninit<T> {
		debug_assert!(!self.is_empty(), "empty buffer");
		debug_assert!(self.len() <= self.capacity(), "size out-of-bounds");
		let back = virtual_index(self.write_index.wrapping_sub(1), self.capacity());
		debug_assert!(back < self.capacity(), "start out-of-bounds");
		&self.buffer[back]
	}

	#[inline]
	fn back_maybe_uninit_mut(&mut self) -> &mut MaybeUninit<T> {
		debug_assert!(!self.is_empty(), "empty buffer");
		debug_assert!(self.len() <= self.capacity(), "size out-of-bounds");
		let back = virtual_index(self.write_index.wrapping_sub(1), self.capacity());
		debug_assert!(back < self.capacity(), "start out-of-bounds");
		&mut self.buffer[back]
	}
}

impl<T: Clone, A: crate::Allocator + Clone> Clone for DoubleEndedRingBuffer<T, A> {
	fn clone(&self) -> Self {
		let mut new = Self::new_in(self.capacity(), Box::allocator(&self.buffer).clone()).unwrap();

		let mut front_index = self.read_index;
		for item in self.iter() {
			let virtual_index = virtual_index(front_index, self.capacity());
			// SAFETY: `dst` is valid for writes since it's a new allocation and is properly aligned since it's the same type
			unsafe { item.clone_to_uninit(NonNull::new_unchecked(new.buffer[virtual_index].as_mut_ptr().cast())) };
			front_index += 1;
		}

		new.read_index = self.read_index;
		new.write_index = self.write_index;
		new
	}
}

impl<T: Debug, A: crate::Allocator + Debug> Debug for DoubleEndedRingBuffer<T, A> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		struct BufferListFmt<'a, T: Debug, A: crate::Allocator + Debug>(&'a DoubleEndedRingBuffer<T, A>);

		impl<'a, T: Debug, A: crate::Allocator + Debug> Debug for BufferListFmt<'a, T, A> {
			fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
				f.debug_list().entries(self.0.iter_all()).finish()
			}
		}

		f.debug_struct("CircularBuffer")
			.field("buffer", &BufferListFmt(self))
			.field("front_index", &self.read_index)
			.field("back_index", &self.write_index)
			.finish()
	}
}

impl<T, A: crate::Allocator> Extend<T> for DoubleEndedRingBuffer<T, A> {
	#[inline]
	fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
		for i in iter {
			self.push_back(i);
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry<T> {
	Occupied(T),
	Vacant,
}

#[inline(always)]
const fn virtual_index(index: usize, capacity: usize) -> usize { index & (capacity - 1) }

mod iter {
	use saga_core::{fmt::Debug, iter::FusedIterator, marker::PhantomData, ops::Range, ptr::NonNull};

	use super::DoubleEndedRingBuffer;
	use crate::{SizedTypeProperties, boxed::Box};

	/// `RingBufferIntoIterator` holds a `RingBuffer` and iterates over it.
	pub struct IntoIterator<T, A: crate::Allocator> {
		rb: super::RingBuffer<T, A>,
	}

	impl<T, A: crate::Allocator> IntoIterator<T, A> {
		#[inline]
		pub const fn new(rb: super::RingBuffer<T, A>) -> Self { Self { rb } }
	}

	impl<T, A: crate::Allocator> Iterator for IntoIterator<T, A> {
		type Item = T;

		#[inline]
		fn next(&mut self) -> Option<Self::Item> { self.rb.pop() }

		fn size_hint(&self) -> (usize, Option<usize>) { (self.rb.len(), Some(self.rb.len())) }
	}

	pub struct Drain<'a, T, A: crate::Allocator> {
		pub(crate) rb: &'a mut DoubleEndedRingBuffer<T, A>,
		pub(crate) phantom: PhantomData<T>,
	}

	impl<'a, T, A: crate::Allocator> Drain<'a, T, A> {
		#[inline(always)]
		pub const fn allocator(&self) -> &A { Box::allocator(&self.rb.buffer) }
	}

	impl<'a, T, A: crate::Allocator> Iterator for Drain<'a, T, A> {
		type Item = T;

		fn next(&mut self) -> Option<T> { self.rb.pop_front() }

		fn size_hint(&self) -> (usize, Option<usize>) { (self.rb.len(), Some(self.rb.len())) }
	}

	pub struct Iter<'rb, T, A: crate::Allocator> {
		rb: &'rb DoubleEndedRingBuffer<T, A>,
		len: usize,
		index: usize,
		phantom: PhantomData<T>,
	}

	impl<'rb, T, A: crate::Allocator> Iter<'rb, T, A> {
		#[inline]
		pub const fn new(rb: &'rb DoubleEndedRingBuffer<T, A>) -> Self {
			Self {
				rb,
				len: rb.len(),
				index: 0,
				phantom: PhantomData,
			}
		}
	}

	impl<'rb, T: 'rb, A: crate::Allocator> Iterator for Iter<'rb, T, A> {
		type Item = &'rb T;

		#[inline]
		fn next(&mut self) -> Option<Self::Item> {
			if self.index < self.len {
				let res = self.rb.get(self.index);
				self.index += 1;
				res
			} else {
				None
			}
		}

		fn size_hint(&self) -> (usize, Option<usize>) { (self.len, Some(self.len)) }
	}

	impl<'rb, T: 'rb, A: crate::Allocator> FusedIterator for Iter<'rb, T, A> {}

	impl<'rb, T: 'rb, A: crate::Allocator> ExactSizeIterator for Iter<'rb, T, A> {}

	impl<'rb, T: 'rb, A: crate::Allocator> DoubleEndedIterator for Iter<'rb, T, A> {
		#[inline]
		fn next_back(&mut self) -> Option<Self::Item> {
			if self.len > 0 && self.index < self.len {
				let res = self.rb.get(self.len - 1);
				self.len -= 1;
				res
			} else {
				None
			}
		}
	}

	pub struct IterMut<'rb, T: 'rb> {
		/// The pointer to the next element to return, or the past-the-end location
		/// if the iterator is empty.
		///
		/// This address will be used for all ZST elements, never changed.
		ptr: NonNull<T>,
		capacity: usize,

		front_index: usize,
		back_index: usize,

		// non_zst_or_zst_len: IterUnion,
		_marker: PhantomData<&'rb mut T>,
	}

	unsafe impl<T: Sync> Sync for IterMut<'_, T> {}
	unsafe impl<T: Send> Send for IterMut<'_, T> {}

	impl<'rb, T: 'rb> IterMut<'rb, T> {
		#[inline]
		pub const fn new<A: crate::Allocator>(rb: &'rb mut DoubleEndedRingBuffer<T, A>) -> Self {
			let buffer = Box::as_non_null(&mut rb.buffer).cast::<T>();

			Self {
				ptr: buffer,
				capacity: rb.capacity(),
				front_index: rb.read_index,
				back_index: rb.write_index,

				_marker: PhantomData,
			}
		}
	}

	impl<'rb, T: 'rb> IterMut<'rb, T> {
		pub const fn is_empty(&self) -> bool { self.front_index == self.back_index }

		pub const fn len(&self) -> usize { self.back_index.wrapping_sub(self.front_index) }
	}

	impl<'rb, T: 'rb> Iterator for IterMut<'rb, T> {
		type Item = &'rb mut T;

		#[inline]
		fn next(&mut self) -> Option<Self::Item> {
			#[allow(unstable_name_collisions)]
			if self.is_empty() {
				return None;
			}

			let virtual_front_index = super::virtual_index(self.front_index, self.capacity);
			self.front_index = self.front_index.wrapping_add(1);

			match T::IS_ZST {
				true => Some(unsafe { self.ptr.as_mut() }),
				false => Some(unsafe { self.ptr.add(virtual_front_index).as_mut() }),
			}
		}

		fn size_hint(&self) -> (usize, Option<usize>) { (self.len(), Some(self.len())) }
	}

	impl<'rb, T: 'rb> FusedIterator for IterMut<'rb, T> {}

	impl<'rb, T: 'rb> ExactSizeIterator for IterMut<'rb, T> {}

	impl<'rb, T: 'rb> DoubleEndedIterator for IterMut<'rb, T> {
		#[inline]
		fn next_back(&mut self) -> Option<Self::Item> {
			#[allow(unstable_name_collisions)]
			if self.is_empty() {
				return None;
			}

			self.back_index = self.back_index.wrapping_sub(1);
			match T::IS_ZST {
				true => Some(unsafe { self.ptr.as_mut() }),
				false => Some(unsafe { self.ptr.add(super::virtual_index(self.back_index, self.capacity)).as_mut() }),
			}
		}
	}

	impl<'rb, T: 'rb> Debug for IterMut<'rb, T> {
		fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
			f.debug_struct("IterMut")
				.field("ptr", &self.ptr)
				.field("capacity", &self.capacity)
				.field("front_index", &self.front_index)
				.field("back_index", &self.back_index)
				.finish()
		}
	}

	pub struct IterAll<'rb, T: 'rb, A: crate::Allocator> {
		rb: &'rb DoubleEndedRingBuffer<T, A>,
		range: CircularRange,
		index: usize,
		phantom: PhantomData<T>,
	}

	impl<'rb, T, A: crate::Allocator> IterAll<'rb, T, A> {
		#[inline]
		pub const fn new(rb: &'rb DoubleEndedRingBuffer<T, A>) -> Self {
			let front = super::virtual_index(rb.read_index, rb.capacity());
			let back = super::virtual_index(rb.write_index, rb.capacity());

			Self {
				rb,
				index: 0,
				range: match rb.is_empty() {
					true => CircularRange::Empty,
					false => {
						if front < back {
							CircularRange::Single(front..back)
						} else {
							CircularRange::Double {
								back_end: back,
								front_start: front,
							}
						}
					},
				},
				phantom: PhantomData,
			}
		}

		pub const fn len(&self) -> usize { self.rb.capacity() - self.index }

		pub const fn is_empty(&self) -> bool { self.len() == 0 }
	}

	impl<'rb, T: 'rb, A: crate::Allocator> Iterator for IterAll<'rb, T, A> {
		type Item = super::Entry<&'rb T>;

		#[inline]
		fn next(&mut self) -> Option<Self::Item> {
			if self.is_empty() {
				return None;
			}

			let val = match self.range {
				CircularRange::Single(ref range) if self.index >= range.start || self.index < range.end => {
					let res = unsafe { self.rb.get_unchecked(self.index).assume_init_ref() };
					super::Entry::Occupied(res)
				},
				CircularRange::Double { back_end, front_start }
					if self.index < back_end || self.index >= front_start =>
				{
					let res = unsafe { self.rb.get_unchecked(self.index).assume_init_ref() };
					super::Entry::Occupied(res)
				},
				_ => super::Entry::Vacant,
			};

			self.index += 1;

			Some(val)
		}

		fn size_hint(&self) -> (usize, Option<usize>) { (self.len(), Some(self.len())) }
	}

	#[derive(Debug, Clone, PartialEq, Eq)]
	enum CircularRange {
		Empty,
		Single(Range<usize>),
		Double { back_end: usize, front_start: usize },
	}
}

#[cfg(test)]
mod tests {
	use log::info;

	use super::*;
	use crate::Global;

	#[test]
	fn test_circular_buffer() {
		let mut buffer = DoubleEndedRingBuffer::<u8>::new_in(8, Global).unwrap();
		let mut sec_buffer = circular_buffer::CircularBuffer::<8, u8>::new();

		assert_eq!(buffer.len(), sec_buffer.len());
		assert_eq!(buffer.capacity(), sec_buffer.capacity());
		assert_eq!(buffer.is_empty(), sec_buffer.is_empty());
		assert!(buffer.is_empty());
		assert_eq!(buffer.is_full(), sec_buffer.is_full());
		assert!(!buffer.is_full());

		for i in 0..8 {
			buffer.push_back(i);
			sec_buffer.push_back(i);

			assert_eq!(buffer.len(), sec_buffer.len());
			assert_eq!(buffer.len(), (i + 1) as usize);
			assert_eq!(buffer.back_index(), (i + 1) as usize);
			assert_eq!(buffer.front_index(), 0);
			assert!(!buffer.is_empty());
		}

		assert_eq!(buffer.is_full(), sec_buffer.is_full());

		for i in (0..8).rev() {
			assert_eq!(buffer.pop_back(), Some(i));
			sec_buffer.pop_back();
			assert_eq!(buffer.len(), i as usize);
			assert!(!buffer.is_full());
		}

		assert_eq!(buffer.is_empty(), sec_buffer.is_empty());

		for i in 0..8 {
			buffer.push_front(i);
			assert_eq!(buffer.len(), (i + 1) as usize);
			assert!(!buffer.is_empty());
		}

		assert!(buffer.is_full());

		for i in (0..8).rev() {
			assert_eq!(buffer.pop_front(), Some(i));
			assert_eq!(buffer.len(), i as usize);
			assert!(!buffer.is_full());
		}

		assert!(buffer.is_empty());
	}

	#[test]
	fn test_circular_buffer_iter_mut() {
		test_log::env_logger::init();

		let mut buffer = DoubleEndedRingBuffer::<u8>::new_in(8, Global).unwrap();
		let mut sec_buffer = circular_buffer::CircularBuffer::<8, u8>::new();

		info!("Buffer: {:#?}", buffer);

		for i in 0..8 {
			buffer.push_back(i);
			sec_buffer.push_back(i);
		}

		info!("Buffer: {:#?}", buffer);

		let mut iter = buffer.iter_mut();
		let mut sec_iter = sec_buffer.iter_mut();

		assert_eq!(iter.len(), 8);
		assert_eq!(sec_iter.len(), 8);
		assert_eq!(iter.next(), Some(&mut 0));
		assert_eq!(sec_iter.next(), Some(&mut 0));
		assert_eq!(iter.next_back(), Some(&mut 7));
		assert_eq!(sec_iter.next_back(), Some(&mut 7));
		assert_eq!(iter.len(), 6);
		assert_eq!(sec_iter.len(), 6);

		assert_eq!(iter.next(), Some(&mut 1));
		assert_eq!(sec_iter.next(), Some(&mut 1));
		assert_eq!(iter.next_back(), Some(&mut 6));
		assert_eq!(sec_iter.next_back(), Some(&mut 6));
	}
}
