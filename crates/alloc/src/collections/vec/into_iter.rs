use saga_core::{
	fmt,
	iter::FusedIterator,
	marker::PhantomData,
	mem::{self, ManuallyDrop, size_of},
	ptr::{self, NonNull},
	slice::{self},
};

use super::{Allocator, Global, RawVec};
use crate::{SizedTypeProperties, collections::vec_deque::VecDeque};

#[cfg(not(no_global_oom_handling))]
use super::Vec;

macro_rules! non_null {
	(mut $place:expr, $t:ident) => {{
		{
			#![allow(unused_unsafe)] // we're sometimes used within an unsafe block
			unsafe { &mut *((&raw mut $place) as *mut NonNull<$t>) }
		}
	}};
	($place:expr, $t:ident) => {{
		{
			#![allow(unused_unsafe)] // we're sometimes used within an unsafe block
			unsafe { *((&raw const $place) as *const NonNull<$t>) }
		}
	}};
}

/// An iterator that moves out of a vector.
///
/// This `struct` is created by the `into_iter` method on [`Vec`](super::Vec)
/// (provided by the [`IntoIterator`] trait).
///
/// # Example
///
/// ```
/// let v = vec![0, 1, 2];
/// let iter: std::vec::IntoIter<_> = v.into_iter();
/// ```
pub struct IntoIter<T, A: Allocator = Global> {
	pub(super) buf: NonNull<T>,
	pub(super) phantom: PhantomData<T>,
	pub(super) cap: usize,
	// the drop impl reconstructs a RawVec from buf, cap and alloc
	// to avoid dropping the allocator twice we need to wrap it into ManuallyDrop
	pub(super) alloc: ManuallyDrop<A>,
	pub(super) ptr: NonNull<T>,
	/// If T is a ZST, this is actually ptr+len. This encoding is picked so that
	/// ptr == end is a quick test for the Iterator being empty, that works
	/// for both ZST and non-ZST.
	/// For non-ZSTs the pointer is treated as `NonNull<T>`
	pub(super) end: *const T,
}

impl<T: fmt::Debug, A: Allocator> fmt::Debug for IntoIter<T, A> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_tuple("IntoIter").field(&self.as_slice()).finish()
	}
}

impl<T, A: Allocator> IntoIter<T, A> {
	/// Returns the remaining items of this iterator as a slice.
	///
	/// # Examples
	///
	/// ```
	/// let vec = vec!['a', 'b', 'c'];
	/// let mut into_iter = vec.into_iter();
	/// assert_eq!(into_iter.as_slice(), &['a', 'b', 'c']);
	/// let _ = into_iter.next().unwrap();
	/// assert_eq!(into_iter.as_slice(), &['b', 'c']);
	/// ```
	pub fn as_slice(&self) -> &[T] { unsafe { slice::from_raw_parts(self.ptr.as_ptr(), self.len()) } }

	/// Returns the remaining items of this iterator as a mutable slice.
	///
	/// # Examples
	///
	/// ```
	/// let vec = vec!['a', 'b', 'c'];
	/// let mut into_iter = vec.into_iter();
	/// assert_eq!(into_iter.as_slice(), &['a', 'b', 'c']);
	/// into_iter.as_mut_slice()[2] = 'z';
	/// assert_eq!(into_iter.next().unwrap(), 'a');
	/// assert_eq!(into_iter.next().unwrap(), 'b');
	/// assert_eq!(into_iter.next().unwrap(), 'z');
	/// ```
	pub fn as_mut_slice(&mut self) -> &mut [T] { unsafe { &mut *self.as_raw_mut_slice() } }

	/// Returns a reference to the underlying allocator.
	#[inline(always)]
	pub fn allocator(&self) -> &A { &self.alloc }

	fn as_raw_mut_slice(&mut self) -> *mut [T] { ptr::slice_from_raw_parts_mut(self.ptr.as_ptr(), self.len()) }

	/// Drops remaining elements and relinquishes the backing allocation.
	///
	/// This method guarantees it won't panic before relinquishing the backing
	/// allocation.
	///
	/// This is roughly equivalent to the following, but more efficient
	///
	/// ```
	/// # let mut vec = Vec::<u8>::with_capacity(10);
	/// # let ptr = vec.as_mut_ptr();
	/// # let mut into_iter = vec.into_iter();
	/// let mut into_iter = std::mem::replace(&mut into_iter, Vec::new().into_iter());
	/// (&mut into_iter).for_each(drop);
	/// std::mem::forget(into_iter);
	/// # // FIXME(https://github.com/rust-lang/miri/issues/3670):
	/// # // use -Zmiri-disable-leak-check instead of unleaking in tests meant to leak.
	/// # drop(unsafe { Vec::<u8>::from_raw_parts(ptr, 0, 10) });
	/// ```
	///
	/// This method is used by in-place iteration, refer to the vec::in_place_collect
	/// documentation for an overview.
	#[cfg(not(no_global_oom_handling))]
	#[cfg(feature = "nightly")]
	pub(super) fn forget_allocation_drop_remaining(&mut self) {
		let remaining = self.as_raw_mut_slice();

		// overwrite the individual fields instead of creating a new
		// struct and then overwriting &mut self.
		// this creates less assembly
		self.cap = 0;
		self.buf = RawVec::new().non_null();
		self.ptr = self.buf;
		self.end = self.buf.as_ptr();

		// Dropping the remaining elements can panic, so this needs to be
		// done only after updating the other fields.
		unsafe {
			ptr::drop_in_place(remaining);
		}
	}

	/// Forgets to Drop the remaining elements while still allowing the backing allocation to be freed.
	#[cfg(feature = "nightly")]
	pub(crate) fn forget_remaining_elements(&mut self) {
		// For the ZST case, it is crucial that we mutate `end` here, not `ptr`.
		// `ptr` must stay aligned, while `end` may be unaligned.
		self.end = self.ptr.as_ptr();
	}

	#[cfg(feature = "nightly")]
	#[cfg(not(no_global_oom_handling))]
	#[inline]
	pub(crate) fn into_vecdeque(self) -> VecDeque<T, A> {
		// Keep our `Drop` impl from dropping the elements and the allocator
		let mut this = ManuallyDrop::new(self);

		// SAFETY: This allocation originally came from a `Vec`, so it passes
		// all those checks. We have `this.buf` ≤ `this.ptr` ≤ `this.end`,
		// so the `offset_from_unsigned`s below cannot wrap, and will produce a well-formed
		// range. `end` ≤ `buf + cap`, so the range will be in-bounds.
		// Taking `alloc` is ok because nothing else is going to look at it,
		// since our `Drop` impl isn't going to run so there's no more code.
		unsafe {
			let buf = this.buf.as_ptr();
			let initialized = if T::IS_ZST {
				// All the pointers are the same for ZSTs, so it's fine to
				// say that they're all at the beginning of the "allocation".
				0..this.len()
			} else {
				this.ptr.offset_from_unsigned(this.buf)..this.end.offset_from_unsigned(buf)
			};
			let cap = this.cap;
			let alloc = ManuallyDrop::take(&mut this.alloc);
			VecDeque::from_contiguous_raw_parts_in(buf, initialized, cap, alloc)
		}
	}
}

impl<T, A: Allocator> AsRef<[T]> for IntoIter<T, A> {
	fn as_ref(&self) -> &[T] { self.as_slice() }
}

unsafe impl<T: Send, A: Allocator + Send> Send for IntoIter<T, A> {}

unsafe impl<T: Sync, A: Allocator + Sync> Sync for IntoIter<T, A> {}

impl<T, A: Allocator> Iterator for IntoIter<T, A> {
	type Item = T;

	#[inline(always)]
	fn next(&mut self) -> Option<T> {
		let ptr = if T::IS_ZST {
			if self.ptr.as_ptr() == self.end.cast_mut() {
				return None;
			}
			// `ptr` has to stay where it is to remain aligned, so we reduce the length by 1 by
			// reducing the `end`.
			self.end = self.end.wrapping_byte_sub(1);
			self.ptr
		} else {
			if self.ptr == non_null!(self.end, T) {
				return None;
			}
			let old = self.ptr;
			self.ptr = unsafe { old.add(1) };
			old
		};
		Some(unsafe { ptr.read() })
	}

	#[inline(always)]
	fn size_hint(&self) -> (usize, Option<usize>) {
		let exact = match T::IS_ZST {
			true => self.end.addr().wrapping_sub(self.ptr.addr().get()),
			false => unsafe { non_null!(self.end, T).offset_from_unsigned(self.ptr) },
		};
		(exact, Some(exact))
	}

	#[inline(always)]
	fn count(self) -> usize { self.len() }

	#[inline]
	fn last(mut self) -> Option<T> { self.next_back() }

	fn fold<B, F>(mut self, mut accum: B, mut f: F) -> B
	where
		F: FnMut(B, Self::Item) -> B,
	{
		match T::IS_ZST {
			true => {
				while self.ptr.as_ptr() != self.end.cast_mut() {
					// SAFETY: we just checked that `self.ptr` is in bounds.
					let tmp = unsafe { self.ptr.read() };
					// See `next` for why we subtract from `end` here.
					self.end = self.end.wrapping_byte_sub(1);
					accum = f(accum, tmp);
				}
			},
			false => {
				// SAFETY: `self.end` can only be null if `T` is a ZST.
				while self.ptr != non_null!(self.end, T) {
					// SAFETY: we just checked that `self.ptr` is in bounds.
					let tmp = unsafe { self.ptr.read() };
					// SAFETY: the maximum this can be is `self.end`.
					// Increment `self.ptr` first to avoid double dropping in the event of a panic.
					self.ptr = unsafe { self.ptr.add(1) };
					accum = f(accum, tmp);
				}
			},
		}
		accum
	}
}

impl<T, A: Allocator> DoubleEndedIterator for IntoIter<T, A> {
	#[inline(always)]
	fn next_back(&mut self) -> Option<T> {
		match T::IS_ZST {
			true if self.ptr.as_ptr() != self.end.cast_mut() => {
				self.end = self.end.wrapping_byte_sub(1);
				Some(unsafe { ptr::read(self.ptr.as_ptr()) })
			},
			false if self.ptr != non_null!(self.end, T) => unsafe {
				self.end = self.end.sub(1);
				Some(ptr::read(self.end))
			},
			_ => None,
		}
	}
}

impl<T, A: Allocator> ExactSizeIterator for IntoIter<T, A> {}

impl<T, A: Allocator> FusedIterator for IntoIter<T, A> {}

// #[doc(hidden)]
// pub trait NonDrop {}

// // T: Copy as approximation for !Drop since get_unchecked does not advance self.ptr
// // and thus we can't implement drop-handling
// impl<T: Copy> NonDrop for T {}

// // TrustedRandomAccess (without NoCoerce) must not be implemented because
// // subtypes/supertypes of `T` might not be `NonDrop`
// unsafe impl<T, A: Allocator> TrustedRandomAccessNoCoerce for IntoIter<T, A>
// where
//     T: NonDrop,
// {
//     const MAY_HAVE_SIDE_EFFECT: bool = false;
// }

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, A: Allocator + Clone> Clone for IntoIter<T, A> {
	fn clone(&self) -> Self {
		let mut vec = Vec::<T, A>::new_in((*self.alloc).clone());
		vec.reserve(self.len());
		vec.extend(self.as_slice().iter().cloned());
		vec.into_iter()
	}
}

impl<T, A: Allocator> Drop for IntoIter<T, A> {
	fn drop(&mut self) {
		struct DropGuard<'a, T, A: Allocator>(&'a mut IntoIter<T, A>);

		impl<T, A: Allocator> Drop for DropGuard<'_, T, A> {
			fn drop(&mut self) {
				unsafe {
					// `IntoIter::alloc` is not used anymore after this and will be dropped by RawVec
					let alloc = ManuallyDrop::take(&mut self.0.alloc);
					// RawVec handles deallocation
					let _ = RawVec::from_raw_parts_in(self.0.buf.as_ptr(), self.0.cap, alloc);
				}
			}
		}

		let guard = DropGuard(self);
		// destroy the remaining elements
		unsafe {
			ptr::drop_in_place(guard.0.as_raw_mut_slice());
		}
		// now `guard` will be dropped and do the rest
	}
}
