mod drain;
mod extract_if;
mod into_iter;
mod partial_eq;
mod splice;

#[cfg(not(no_global_oom_handling))]
mod spec_extend;
#[cfg(not(no_global_oom_handling))]
mod spec_extend_from_within;
#[cfg(not(no_global_oom_handling))]
mod spec_from_elem;

use saga_core::{
	cmp::Ordering,
	fmt::Debug,
	hash::{Hash, Hasher},
	marker::PhantomData,
	mem::{ManuallyDrop, MaybeUninit, size_of},
	ops::{self, Index, IndexMut, Range, RangeBounds},
	ptr::{self, NonNull},
	slice::{self, SliceIndex},
};

use saga_core::alloc::{CloneIn, FromIteratorIn};

use super::raw_vec::RawVec;
use crate::{
	Allocator,
	SizedTypeProperties,
	allocator::Global,
	assume,
	borrow::{Cow, ToOwnedIn},
	boxed::{self, Box},
	collections::TryReserveError,
	slice::AllocSliceExt,
};

#[cfg(not(no_global_oom_handling))]
use self::{spec_extend::SpecExtend, spec_extend_from_within::ExtendFromWithinSpec, spec_from_elem::SpecFromElem};

#[cfg(not(no_global_oom_handling))]
pub use self::{drain::Drain, extract_if::ExtractIf, into_iter::IntoIter, splice::Splice};

pub struct Vec<T, A: Allocator = Global> {
	buf: RawVec<T, A>,
	len: usize,
}

impl<T> Vec<T> {
	#[inline]
	#[must_use]
	pub const fn new() -> Self {
		Vec {
			buf: RawVec::new(),
			len: 0,
		}
	}

	#[cfg(not(no_global_oom_handling))]
	#[inline]
	#[must_use]
	pub fn with_capacity(capacity: usize) -> Self {
		Self {
			buf: RawVec::with_capacity_in(capacity, Global),
			len: 0,
		}
	}

	#[inline]
	pub fn try_with_capacity(capacity: usize) -> Result<Self, TryReserveError> {
		Self::try_with_capacity_in(capacity, Global)
	}

	pub fn into_raw_parts(self) -> (*mut T, usize, usize) {
		let (ptr, len, capacity, _) = self.into_raw_parts_with_alloc();
		(ptr, len, capacity)
	}

	pub unsafe fn from_raw_parts(ptr: *mut T, len: usize, capacity: usize) -> Self {
		Self::from_raw_parts_in(ptr, len, capacity, Global)
	}

	pub fn into_parts(self) -> (NonNull<T>, usize, usize) {
		let (ptr, len, capacity) = self.into_raw_parts();
		// SAFETY: A `Vec` always has a non-null pointer.
		(unsafe { NonNull::new_unchecked(ptr) }, len, capacity)
	}

	pub unsafe fn from_parts(ptr: NonNull<T>, length: usize, capacity: usize) -> Self {
		Self::from_raw_parts_in(ptr.as_ptr(), length, capacity, Global)
	}

	pub fn to_std(self) -> ::alloc::vec::Vec<T> {
		let (ptr, len, capacity) = self.into_raw_parts();
		unsafe { ::alloc::vec::Vec::from_raw_parts(ptr, len, capacity) }
	}
}

impl<T, A: Allocator> Vec<T, A> {
	#[inline]
	#[must_use]
	pub const fn new_in(alloc: A) -> Self {
		// alloc::vec::Vec::try_reserve(&mut self, additional)
		Self {
			buf: RawVec::new_in(alloc),
			len: 0,
		}
	}
}

impl<T, A: Allocator> Vec<T, A> {
	#[cfg(not(no_global_oom_handling))]
	#[inline]
	#[must_use]
	pub fn with_capacity_in(cap: usize, alloc: A) -> Self {
		Self {
			buf: RawVec::with_capacity_in(cap, alloc),
			len: 0,
		}
	}

	#[inline]
	pub fn try_with_capacity_in(cap: usize, alloc: A) -> Result<Self, TryReserveError> {
		Ok(Self {
			buf: RawVec::try_with_capacity_in(cap, alloc)?,
			len: 0,
		})
	}

	#[cfg(not(no_global_oom_handling))]
	pub fn into_boxed_slice(mut self) -> boxed::Box<[T], A> {
		unsafe {
			self.shrink_to_fit();
			let me = ManuallyDrop::new(self);
			let buf = ptr::read(&me.buf);
			let len = me.len();
			buf.into_box(len).assume_init()
		}
	}

	pub fn into_raw_parts_with_alloc(self) -> (*mut T, usize, usize, A) {
		let mut me = ManuallyDrop::new(self);
		let len = me.len();
		let capacity = me.capacity();
		let ptr = me.as_mut_ptr();
		let alloc = unsafe { ptr::read(me.allocator()) };
		(ptr, len, capacity, alloc)
	}

	pub unsafe fn from_raw_parts_in(ptr: *mut T, len: usize, capacity: usize, alloc: A) -> Self {
		Self {
			buf: RawVec::from_raw_parts_in(ptr, capacity, alloc),
			len,
		}
	}

	#[doc(alias = "into_non_null_parts_with_alloc")]
	#[inline]
	pub fn into_parts_with_alloc(self) -> (NonNull<T>, usize, usize, A) {
		let (ptr, len, capacity, alloc) = self.into_raw_parts_with_alloc();
		// SAFETY: A `Vec` always has a non-null pointer.
		(unsafe { NonNull::new_unchecked(ptr) }, len, capacity, alloc)
	}

	#[doc(alias = "from_non_null_parts_in")]
	#[inline]
	pub unsafe fn from_parts_in(ptr: NonNull<T>, length: usize, capacity: usize, alloc: A) -> Self {
		unsafe {
			Vec {
				buf: RawVec::from_non_null_in(ptr, capacity, alloc),
				len: length,
			}
		}
	}

	#[inline]
	pub fn leak<'a>(self) -> &'a mut [T]
	where
		A: 'a,
	{
		let mut me = ManuallyDrop::new(self);
		unsafe { slice::from_raw_parts_mut(me.as_mut_ptr(), me.len) }
	}
}

impl<T, A: Allocator> Vec<T, A> {
	#[doc(alias("length", "size"))]
	#[inline]
	pub const fn len(&self) -> usize { self.len }

	#[inline]
	pub unsafe fn set_len(&mut self, new_len: usize) {
		debug_assert!(new_len <= self.capacity());

		self.len = new_len;
	}

	#[inline]
	pub const fn capacity(&self) -> usize { self.buf.capacity() }

	pub const fn allocator(&self) -> &A { self.buf.allocator() }

	pub const fn is_empty(&self) -> bool { self.len() == 0 }

	pub const fn as_slice(&self) -> &[T] { unsafe { slice::from_raw_parts(self.as_ptr(), self.len()) } }

	pub fn as_mut_slice(&mut self) -> &mut [T] { unsafe { slice::from_raw_parts_mut(self.as_mut_ptr(), self.len()) } }

	pub const fn as_ptr(&self) -> *const T { self.buf.ptr() }

	pub fn as_mut_ptr(&mut self) -> *mut T { self.buf.ptr() }

	pub fn as_non_null(&mut self) -> NonNull<T> { self.buf.non_null() }

	#[cfg(not(no_global_oom_handling))]
	pub fn reserve(&mut self, additional: usize) { self.buf.reserve(self.len, additional); }

	#[cfg(not(no_global_oom_handling))]
	pub fn reserve_exact(&mut self, additional: usize) { self.buf.reserve_exact(self.len, additional); }

	/// Tries to reserve capacity for at least `additional` more elements to be inserted
	/// in the given `Vec<T>`. The collection may reserve more space to speculatively avoid
	/// frequent reallocations. After calling `try_reserve`, capacity will be
	/// greater than or equal to `self.len() + additional` if it returns
	/// `Ok(())`. Does nothing if capacity is already sufficient. This method
	/// preserves the contents even if an error occurs.
	///
	/// # Errors
	///
	/// If the capacity overflows, or the allocator reports a failure, then an error
	/// is returned.
	///
	/// # Examples
	///
	/// ```
	/// use std::collections::TryReserveError;
	///
	/// fn process_data(data: &[u32]) -> Result<Vec<u32>, TryReserveError> {
	///     let mut output = Vec::new();
	///
	///     // Pre-reserve the memory, exiting if we can't
	///     output.try_reserve(data.len())?;
	///
	///     // Now we know this can't OOM in the middle of our complex work
	///     output.extend(data.iter().map(|&val| {
	///         val * 2 + 5 // very complicated
	///     }));
	///
	///     Ok(output)
	/// }
	/// # process_data(&[1, 2, 3]).expect("why is the test harness OOMing on 12 bytes?");
	/// ```
	pub fn try_reserve(&mut self, additional: usize) -> Result<(), TryReserveError> {
		self.buf.try_reserve(self.len, additional)
	}

	/// Tries to reserve the minimum capacity for at least `additional`
	/// elements to be inserted in the given `Vec<T>`. Unlike [`try_reserve`],
	/// this will not deliberately over-allocate to speculatively avoid frequent
	/// allocations. After calling `try_reserve_exact`, capacity will be greater
	/// than or equal to `self.len() + additional` if it returns `Ok(())`.
	/// Does nothing if the capacity is already sufficient.
	///
	/// Note that the allocator may give the collection more space than it
	/// requests. Therefore, capacity can not be relied upon to be precisely
	/// minimal. Prefer [`try_reserve`] if future insertions are expected.
	///
	/// [`try_reserve`]: Vec::try_reserve
	///
	/// # Errors
	///
	/// If the capacity overflows, or the allocator reports a failure, then an error
	/// is returned.
	///
	/// # Examples
	///
	/// ```
	/// use std::collections::TryReserveError;
	///
	/// fn process_data(data: &[u32]) -> Result<Vec<u32>, TryReserveError> {
	///     let mut output = Vec::new();
	///
	///     // Pre-reserve the memory, exiting if we can't
	///     output.try_reserve_exact(data.len())?;
	///
	///     // Now we know this can't OOM in the middle of our complex work
	///     output.extend(data.iter().map(|&val| {
	///         val * 2 + 5 // very complicated
	///     }));
	///
	///     Ok(output)
	/// }
	/// # process_data(&[1, 2, 3]).expect("why is the test harness OOMing on 12 bytes?");
	/// ```
	pub fn try_reserve_exact(&mut self, additional: usize) -> Result<(), TryReserveError> {
		self.buf.try_reserve_exact(self.len, additional)
	}

	#[cfg(not(no_global_oom_handling))]
	pub fn shrink_to_fit(&mut self) {
		// The capacity is never less than the length, and there's nothing to do when
		// they are equal, so we can avoid the panic case in `RawVec::shrink_to_fit`
		// by only calling it with a greater capacity.
		if self.capacity() > self.len {
			self.buf.shrink_to_fit(self.len);
		}
	}

	#[cfg(not(no_global_oom_handling))]
	#[track_caller]
	pub fn shrink_to(&mut self, min_capacity: usize) {
		if self.capacity() > min_capacity {
			self.buf.shrink_to_fit(core::cmp::max(self.len, min_capacity));
		}
	}

	#[cfg(not(no_global_oom_handling))]
	#[inline]
	#[doc(alias("push_back", "put", "append"))]
	pub fn push(&mut self, value: T) {
		// Inform codegen that the length does not change across grow_one().
		let len = self.len;
		// This will panic or abort if we would allocate > isize::MAX bytes
		// or if the length increment would overflow for zero-sized types.
		if len == self.buf.capacity() {
			self.buf.grow_one();
		}

		unsafe {
			let end = self.as_mut_ptr().add(len);
			ptr::write(end, value);
			self.len = len + 1;
		}

		// if self.len == self.buf.capacity() {
		// 	self.buf.reserve_for_push(self.len);
		// }

		// unsafe {
		// 	let end = self.as_mut_ptr().add(self.len);
		// 	ptr::write(end, value);
		// 	self.len += 1;
		// }
	}

	pub fn try_push(&mut self, value: T) -> Result<(), T> {
		let len = self.len;
		// This will panic or abort if we would allocate > isize::MAX bytes
		// or if the length increment would overflow for zero-sized types.
		if len == self.buf.capacity() {
			let Ok(_) = self.buf.try_reserve_for_push(len) else {
				return Err(value);
			};
		}

		unsafe {
			let end = self.as_mut_ptr().add(len);
			ptr::write(end, value);
			self.len = len + 1;
		}

		Ok(())
	}

	pub fn push_within_capacity(&mut self, value: T) -> Result<(), T> {
		if self.len == self.buf.capacity() {
			return Err(value);
		}

		unsafe {
			let end = self.as_mut_ptr().add(self.len);
			ptr::write(end, value);
			self.len += 1;
		}

		Ok(())
	}

	#[inline]
	pub fn pop(&mut self) -> Option<T> {
		if self.len == 0 {
			return None;
		}

		unsafe {
			self.len -= 1;
			assume(self.len < self.capacity());
			Some(ptr::read(self.as_ptr().add(self.len)))
		}
	}

	#[inline]
	pub fn clear(&mut self) {
		let elems: *mut [T] = self.as_mut_slice();

		// SAFETY:
		// - `elems` comes directly from `as_mut_slice` and is therefore valid.
		// - Setting `self.len` before calling `drop_in_place` means that,
		//   if an element's `Drop` impl panics, the vector's `Drop` impl will
		//   do nothing (leaking the rest of the elements) instead of dropping
		//   some twice.
		unsafe {
			self.len = 0;
			ptr::drop_in_place(elems);
		}
	}

	#[inline]
	pub fn iter(&self) -> slice::Iter<'_, T> { self.as_slice().iter() }

	#[inline]
	pub fn iter_mut(&mut self) -> slice::IterMut<'_, T> { self.as_mut_slice().iter_mut() }

	/// Removes an element from the vector and returns it.
	///
	/// The removed element is replaced by the last element of the vector.
	///
	/// This does not preserve ordering, but is *O*(1).
	/// If you need to preserve the element order, use [`remove`] instead.
	///
	/// [`remove`]: Vec::remove
	///
	/// # Panics
	///
	/// Panics if `index` is out of bounds.
	///
	/// # Examples
	///
	/// ```
	/// let mut v = vec!["foo", "bar", "baz", "qux"];
	///
	/// assert_eq!(v.swap_remove(1), "bar");
	/// assert_eq!(v, ["foo", "qux", "baz"]);
	///
	/// assert_eq!(v.swap_remove(0), "foo");
	/// assert_eq!(v, ["baz", "qux"]);
	/// ```
	#[inline(always)]
	pub fn swap_remove(&mut self, index: usize) -> T {
		#[cold]
		#[inline(never)]
		fn assert_failed(index: usize, len: usize) -> ! {
			panic!("swap_remove index (is {}) should be < len (is {})", index, len);
		}

		let len = self.len();
		if index >= len {
			assert_failed(index, len);
		}

		unsafe {
			// We replace self[index] with the last element. Note that if the
			// bounds check above succeeds there must be a last element (which
			// can be self[index] itself).
			let value = ptr::read(self.as_ptr().add(index));
			let base_ptr = self.as_mut_ptr();
			ptr::copy(base_ptr.add(len - 1), base_ptr.add(index), 1);
			self.set_len(len - 1);
			value
		}
	}

	/// Places an element at position `index` within the vector, returning the
	/// element previously stored there.
	///
	/// # Panics
	/// Panics if `index` is out of bounds.
	///
	/// # Examples
	/// ```
	/// let mut backing_region = [core::mem::MaybeUninit::<u32>::uninit(); 4];
	/// let mut vec = coca::collections::SliceVec::<u32>::from(&mut backing_region[..]);
	/// vec.push(1); vec.push(2); vec.push(3);
	///
	/// assert_eq!(vec.replace(1, 4), 2);
	/// assert_eq!(vec, &[1, 4, 3][..]);
	/// ```
	pub fn replace(&mut self, index: usize, element: T) -> T {
		#[cold]
		#[inline(never)]
		fn assert_failed(index: usize, len: usize) -> ! {
			panic!("replacement index (is {}) should be < len (is {})", index, len);
		}

		let idx = index;
		let len = self.len;
		if idx >= len {
			assert_failed(idx, len);
		}

		// let p = mut_ptr_at_index(&mut self.buf, idx);
		let p = unsafe { self.as_mut_ptr().add(idx) };
		unsafe { ptr::replace(p, element) }
	}

	pub fn drain<R>(&mut self, range: R) -> Drain<'_, T, A>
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

		// Replaced by code below
		let Range { start, end } = saga_core::slice::range(range, ..len);

		unsafe {
			// set self.vec length's to start, to be safe in case Drain is leaked
			self.set_len(start);
			let range_slice = slice::from_raw_parts(self.as_ptr().add(start), end - start);
			Drain {
				tail_start: end,
				tail_len: len - end,
				iter: range_slice.iter(),
				vec: NonNull::from(self),
			}
		}
	}

	#[inline(always)]
	pub fn truncate(&mut self, len: usize) {
		// This is safe because:
		//
		// * the slice passed to `drop_in_place` is valid; the `len > self.len`
		//   case avoids creating an invalid slice, and
		// * the `len` of the vector is shrunk before calling `drop_in_place`,
		//   such that no value will be dropped twice in case `drop_in_place`
		//   were to panic once (if it panics twice, the program aborts).
		unsafe {
			// Note: It's intentional that this is `>` and not `>=`.
			//       Changing it to `>=` has negative performance
			//       implications in some cases. See #78884 for more.
			if len > self.len {
				return;
			}
			let remaining_len = self.len - len;
			let s = ptr::slice_from_raw_parts_mut(self.as_mut_ptr().add(len), remaining_len);
			self.len = len;
			ptr::drop_in_place(s);
		}
	}

	pub fn retain<F>(&mut self, mut f: F)
	where
		F: FnMut(&T) -> bool,
	{
		self.retain_mut(|elem| f(elem));
	}

	pub fn retain_mut<F>(&mut self, mut f: F)
	where
		F: FnMut(&mut T) -> bool,
	{
		let original_len = self.len();
		// Avoid double drop if the drop guard is not executed,
		// since we may make some holes during the process.
		unsafe { self.set_len(0) };

		// Vec: [Kept, Kept, Hole, Hole, Hole, Hole, Unchecked, Unchecked]
		//      |<-              processed len   ->| ^- next to check
		//                  |<-  deleted cnt     ->|
		//      |<-              original_len                          ->|
		// Kept: Elements which predicate returns true on.
		// Hole: Moved or dropped element slot.
		// Unchecked: Unchecked valid elements.
		//
		// This drop guard will be invoked when predicate or `drop` of element panicked.
		// It shifts unchecked elements to cover holes and `set_len` to the correct length.
		// In cases when predicate and `drop` never panick, it will be optimized out.
		struct BackshiftOnDrop<'a, T, A: Allocator> {
			v: &'a mut Vec<T, A>,
			processed_len: usize,
			deleted_cnt: usize,
			original_len: usize,
		}

		impl<T, A: Allocator> Drop for BackshiftOnDrop<'_, T, A> {
			fn drop(&mut self) {
				if self.deleted_cnt > 0 {
					// SAFETY: Trailing unchecked items must be valid since we never touch them.
					unsafe {
						ptr::copy(
							self.v.as_ptr().add(self.processed_len),
							self.v.as_mut_ptr().add(self.processed_len - self.deleted_cnt),
							self.original_len - self.processed_len,
						);
					}
				}
				// SAFETY: After filling holes, all items are in contiguous memory.
				unsafe {
					self.v.set_len(self.original_len - self.deleted_cnt);
				}
			}
		}

		let mut g = BackshiftOnDrop {
			v: self,
			processed_len: 0,
			deleted_cnt: 0,
			original_len,
		};

		fn process_loop<F, T, A: Allocator, const DELETED: bool>(
			original_len: usize,
			f: &mut F,
			g: &mut BackshiftOnDrop<'_, T, A>,
		) where
			F: FnMut(&mut T) -> bool,
		{
			while g.processed_len != original_len {
				// SAFETY: Unchecked element must be valid.
				let cur = unsafe { &mut *g.v.as_mut_ptr().add(g.processed_len) };
				if !f(cur) {
					// Advance early to avoid double drop if `drop_in_place` panicked.
					g.processed_len += 1;
					g.deleted_cnt += 1;
					// SAFETY: We never touch this element again after dropped.
					unsafe { ptr::drop_in_place(cur) };
					// We already advanced the counter.
					if DELETED {
						continue;
					} else {
						break;
					}
				}
				if DELETED {
					// SAFETY: `deleted_cnt` > 0, so the hole slot must not overlap with current element.
					// We use copy for move, and never touch this element again.
					unsafe {
						let hole_slot = g.v.as_mut_ptr().add(g.processed_len - g.deleted_cnt);
						ptr::copy_nonoverlapping(cur, hole_slot, 1);
					}
				}
				g.processed_len += 1;
			}
		}

		// Stage 1: Nothing was deleted.
		process_loop::<F, T, A, false>(original_len, &mut f, &mut g);

		// Stage 2: Some elements were deleted.
		process_loop::<F, T, A, true>(original_len, &mut f, &mut g);

		// All item are processed. This can be optimized to `set_len` by LLVM.
		drop(g);
	}

	/// Splits the collection into two at the given index.
	///
	/// Returns a newly allocated vector containing the elements in the range
	/// `[at, len)`. After the call, the original vector will be left containing
	/// the elements `[0, at)` with its previous capacity unchanged.
	///
	/// - If you want to take ownership of the entire contents and capacity of
	///   the vector, see [`mem::take`] or [`mem::replace`].
	/// - If you don't need the returned vector at all, see [`Vec::truncate`].
	/// - If you want to take ownership of an arbitrary subslice, or you don't
	///   necessarily want to store the removed items in a vector, see [`Vec::drain`].
	///
	/// # Panics
	///
	/// Panics if `at > len`.
	///
	/// # Examples
	///
	/// ```
	/// let mut vec = vec!['a', 'b', 'c'];
	/// let vec2 = vec.split_off(1);
	/// assert_eq!(vec, ['a']);
	/// assert_eq!(vec2, ['b', 'c']);
	/// ```
	#[cfg(not(no_global_oom_handling))]
	#[inline]
	#[must_use = "use `.truncate()` if you don't need the other half"]
	#[track_caller]
	pub fn split_off(&mut self, at: usize) -> Self
	where
		A: Clone,
	{
		#[cold]
		#[cfg_attr(not(feature = "panic_immediate_abort"), inline(never))]
		#[track_caller]
		// #[optimize(size)]
		fn assert_failed(at: usize, len: usize) -> ! {
			panic!("`at` split index (is {at}) should be <= len (is {len})");
		}

		if at > self.len() {
			assert_failed(at, self.len());
		}

		let other_len = self.len - at;
		let mut other = Vec::with_capacity_in(other_len, self.allocator().clone());

		// Unsafely `set_len` and copy items to `other`.
		unsafe {
			self.set_len(at);
			other.set_len(other_len);

			ptr::copy_nonoverlapping(self.as_ptr().add(at), other.as_mut_ptr(), other.len());
		}
		other
	}

	/// Resizes the `Vec` in-place so that `len` is equal to `new_len`.
	///
	/// If `new_len` is greater than `len`, the `Vec` is extended by the
	/// difference, with each additional slot filled with the result of
	/// calling the closure `f`. The return values from `f` will end up
	/// in the `Vec` in the order they have been generated.
	///
	/// If `new_len` is less than `len`, the `Vec` is simply truncated.
	///
	/// This method uses a closure to create new values on every push. If
	/// you'd rather [`Clone`] a given value, use [`Vec::resize`]. If you
	/// want to use the [`Default`] trait to generate values, you can
	/// pass [`Default::default`] as the second argument.
	///
	/// # Examples
	///
	/// ```
	/// let mut vec = vec![1, 2, 3];
	/// vec.resize_with(5, Default::default);
	/// assert_eq!(vec, [1, 2, 3, 0, 0]);
	///
	/// let mut vec = vec![];
	/// let mut p = 1;
	/// vec.resize_with(4, || { p *= 2; p });
	/// assert_eq!(vec, [2, 4, 8, 16]);
	/// ```
	#[cfg(not(no_global_oom_handling))]
	#[track_caller]
	pub fn resize_with<F>(&mut self, new_len: usize, f: F)
	where
		F: FnMut() -> T,
	{
		let len = self.len();
		if new_len > len {
			self.extend_trusted(core::iter::repeat_with(f).take(new_len - len));
		} else {
			self.truncate(new_len);
		}
	}

	/// Returns the remaining spare capacity of the vector as a slice of
	/// `MaybeUninit<T>`.
	///
	/// The returned slice can be used to fill the vector with data (e.g. by
	/// reading from a file) before marking the data as initialized using the
	/// [`set_len`] method.
	///
	/// [`set_len`]: Vec::set_len
	///
	/// # Examples
	///
	/// ```
	/// // Allocate vector big enough for 10 elements.
	/// let mut v = Vec::with_capacity(10);
	///
	/// // Fill in the first 3 elements.
	/// let uninit = v.spare_capacity_mut();
	/// uninit[0].write(0);
	/// uninit[1].write(1);
	/// uninit[2].write(2);
	///
	/// // Mark the first 3 elements of the vector as being initialized.
	/// unsafe {
	///     v.set_len(3);
	/// }
	///
	/// assert_eq!(&v, &[0, 1, 2]);
	/// ```
	#[inline]
	pub fn spare_capacity_mut(&mut self) -> &mut [MaybeUninit<T>] {
		// Note:
		// This method is not implemented in terms of `split_at_spare_mut`,
		// to prevent invalidation of pointers to the buffer.
		unsafe {
			slice::from_raw_parts_mut(
				self.as_mut_ptr().add(self.len) as *mut MaybeUninit<T>,
				self.buf.capacity() - self.len,
			)
		}
	}

	/// Returns vector content as a slice of `T`, along with the remaining spare
	/// capacity of the vector as a slice of `MaybeUninit<T>`.
	///
	/// The returned spare capacity slice can be used to fill the vector with data
	/// (e.g. by reading from a file) before marking the data as initialized using
	/// the [`set_len`] method.
	///
	/// [`set_len`]: Vec::set_len
	///
	/// Note that this is a low-level API, which should be used with care for
	/// optimization purposes. If you need to append data to a `Vec`
	/// you can use [`push`], [`extend`], [`extend_from_slice`],
	/// [`extend_from_within`], [`insert`], [`append`], [`resize`] or
	/// [`resize_with`], depending on your exact needs.
	///
	/// [`push`]: Vec::push
	/// [`extend`]: Vec::extend
	/// [`extend_from_slice`]: Vec::extend_from_slice
	/// [`extend_from_within`]: Vec::extend_from_within
	/// [`insert`]: Vec::insert
	/// [`append`]: Vec::append
	/// [`resize`]: Vec::resize
	/// [`resize_with`]: Vec::resize_with
	///
	/// # Examples
	///
	/// ```
	/// #![feature(vec_split_at_spare)]
	///
	/// let mut v = vec![1, 1, 2];
	///
	/// // Reserve additional space big enough for 10 elements.
	/// v.reserve(10);
	///
	/// let (init, uninit) = v.split_at_spare_mut();
	/// let sum = init.iter().copied().sum::<u32>();
	///
	/// // Fill in the next 4 elements.
	/// uninit[0].write(sum);
	/// uninit[1].write(sum * 2);
	/// uninit[2].write(sum * 3);
	/// uninit[3].write(sum * 4);
	///
	/// // Mark the 4 elements of the vector as being initialized.
	/// unsafe {
	///     let len = v.len();
	///     v.set_len(len + 4);
	/// }
	///
	/// assert_eq!(&v, &[1, 1, 2, 4, 8, 12, 16]);
	/// ```
	#[inline]
	pub fn split_at_spare_mut(&mut self) -> (&mut [T], &mut [MaybeUninit<T>]) {
		// SAFETY:
		// - len is ignored and so never changed
		let (init, spare, _) = unsafe { self.split_at_spare_mut_with_len() };
		(init, spare)
	}

	/// Safety: changing returned .2 (&mut usize) is considered the same as calling `.set_len(_)`.
	///
	/// This method provides unique access to all vec parts at once in `extend_from_within`.
	unsafe fn split_at_spare_mut_with_len(&mut self) -> (&mut [T], &mut [MaybeUninit<T>], &mut usize) {
		let ptr = self.as_mut_ptr();
		// SAFETY:
		// - `ptr` is guaranteed to be valid for `self.len` elements
		// - but the allocation extends out to `self.buf.capacity()` elements, possibly
		// uninitialized
		let spare_ptr = unsafe { ptr.add(self.len) };
		let spare_ptr = spare_ptr.cast::<MaybeUninit<T>>();
		let spare_len = self.buf.capacity() - self.len;

		// SAFETY:
		// - `ptr` is guaranteed to be valid for `self.len` elements
		// - `spare_ptr` is pointing one element past the buffer, so it doesn't overlap with `initialized`
		unsafe {
			let initialized = slice::from_raw_parts_mut(ptr, self.len);
			let spare = slice::from_raw_parts_mut(spare_ptr, spare_len);

			(initialized, spare, &mut self.len)
		}
	}
}

impl<T: Clone, A: Allocator> Vec<T, A> {
	/// Resizes the `Vec` in-place so that `len` is equal to `new_len`.
	///
	/// If `new_len` is greater than `len`, the `Vec` is extended by the
	/// difference, with each additional slot filled with `value`.
	/// If `new_len` is less than `len`, the `Vec` is simply truncated.
	///
	/// This method requires `T` to implement [`Clone`],
	/// in order to be able to clone the passed value.
	/// If you need more flexibility (or want to rely on [`Default`] instead of
	/// [`Clone`]), use [`Vec::resize_with`].
	/// If you only need to resize to a smaller size, use [`Vec::truncate`].
	///
	/// # Examples
	///
	/// ```
	/// let mut vec = vec!["hello"];
	/// vec.resize(3, "world");
	/// assert_eq!(vec, ["hello", "world", "world"]);
	///
	/// let mut vec = vec!['a', 'b', 'c', 'd'];
	/// vec.resize(2, '_');
	/// assert_eq!(vec, ['a', 'b']);
	/// ```
	#[cfg(not(no_global_oom_handling))]
	#[track_caller]
	pub fn resize(&mut self, new_len: usize, value: T) {
		let len = self.len();

		if new_len > len {
			self.extend_with(new_len - len, value)
		} else {
			self.truncate(new_len);
		}
	}

	/// Clones and appends all elements in a slice to the `Vec`.
	///
	/// Iterates over the slice `other`, clones each element, and then appends
	/// it to this `Vec`. The `other` slice is traversed in-order.
	///
	/// Note that this function is same as [`extend`] except that it is
	/// specialized to work with slices instead. If and when Rust gets
	/// specialization this function will likely be deprecated (but still
	/// available).
	///
	/// # Examples
	///
	/// ```
	/// let mut vec = vec![1];
	/// vec.extend_from_slice(&[2, 3, 4]);
	/// assert_eq!(vec, [1, 2, 3, 4]);
	/// ```
	///
	/// [`extend`]: Vec::extend
	#[cfg(not(no_global_oom_handling))]
	#[track_caller]
	pub fn extend_from_slice(&mut self, other: &[T]) { self.spec_extend(other.iter()) }

	/// Given a range `src`, clones a slice of elements in that range and appends it to the end.
	///
	/// `src` must be a range that can form a valid subslice of the `Vec`.
	///
	/// # Panics
	///
	/// Panics if starting index is greater than the end index
	/// or if the index is greater than the length of the vector.
	///
	/// # Examples
	///
	/// ```
	/// let mut characters = vec!['a', 'b', 'c', 'd', 'e'];
	/// characters.extend_from_within(2..);
	/// assert_eq!(characters, ['a', 'b', 'c', 'd', 'e', 'c', 'd', 'e']);
	///
	/// let mut numbers = vec![0, 1, 2, 3, 4];
	/// numbers.extend_from_within(..2);
	/// assert_eq!(numbers, [0, 1, 2, 3, 4, 0, 1]);
	///
	/// let mut strings = vec![String::from("hello"), String::from("world"), String::from("!")];
	/// strings.extend_from_within(1..=2);
	/// assert_eq!(strings, ["hello", "world", "!", "world", "!"]);
	/// ```
	#[cfg(not(no_global_oom_handling))]
	#[track_caller]
	pub fn extend_from_within<R>(&mut self, src: R)
	where
		R: RangeBounds<usize>,
	{
		let range = saga_core::slice::range(src, ..self.len());
		self.reserve(range.len());

		// SAFETY:
		// - `slice::range` guarantees that the given range is valid for indexing self
		unsafe {
			self.spec_extend_from_within(range);
		}
	}
}

impl<T: Clone, A: Allocator> Vec<T, A> {
	#[cfg(not(no_global_oom_handling))]
	#[track_caller]
	/// Extend the vector by `n` clones of value.
	fn extend_with(&mut self, n: usize, value: T) {
		self.reserve(n);

		unsafe {
			let mut ptr = self.as_mut_ptr().add(self.len());
			// Use SetLenOnDrop to work around bug where compiler
			// might not realize the store through `ptr` through self.set_len()
			// don't alias.
			let mut local_len = SetLenOnDrop::new(&mut self.len);

			// Write all elements except the last one
			for _ in 1..n {
				ptr::write(ptr, value.clone());
				ptr = ptr.add(1);
				// Increment the length in every step in case clone() panics
				local_len.increment_len(1);
			}

			if n > 0 {
				// We can write the last element directly without cloning needlessly
				ptr::write(ptr, value);
				local_len.increment_len(1);
			}

			// len set by scope guard
		}
	}
}

impl<T, A: Allocator> Drop for Vec<T, A> {
	#[inline]
	fn drop(&mut self) {
		// SAFETY: The elements are valid for reads and drops.
		unsafe {
			ptr::drop_in_place(self.as_mut_slice());
		}
	}
}

impl<T: Debug, A: Allocator + Debug> Debug for Vec<T, A> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_list().entries(self.iter()).finish()
	}
}

impl<T: Default, A: Allocator + Default> Default for Vec<T, A> {
	#[inline]
	fn default() -> Self { Self::new_in(Default::default()) }
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, A: Allocator + Clone> Clone for Vec<T, A> {
	#[track_caller]
	fn clone(&self) -> Self {
		let alloc = self.allocator().clone();
		<[T] as crate::slice::AllocSliceExt<T>>::to_vec_in(&**self, alloc)
	}

	/// Overwrites the contents of `self` with a clone of the contents of `source`.
	///
	/// This method is preferred over simply assigning `source.clone()` to `self`,
	/// as it avoids reallocation if possible. Additionally, if the element type
	/// `T` overrides `clone_from()`, this will reuse the resources of `self`'s
	/// elements as well.
	///
	/// # Examples
	///
	/// ```
	/// let x = vec![5, 6, 7];
	/// let mut y = vec![8, 9, 10];
	/// let yp: *const i32 = y.as_ptr();
	///
	/// y.clone_from(&x);
	///
	/// // The value is the same
	/// assert_eq!(x, y);
	///
	/// // And no reallocation occurred
	/// assert_eq!(yp, y.as_ptr());
	/// ```
	#[track_caller]
	fn clone_from(&mut self, source: &Self) { crate::slice::SpecCloneIntoVec::clone_into(source.as_slice(), self); }
}

impl<T: Clone, A1: Allocator> CloneIn for Vec<T, A1> {
	type Cloned<A: Allocator> = Vec<T, A>;

	// fn clone_in(&self, alloc: A) -> Self {
	// 	let mut new = Self::new_in(alloc);
	// 	new.extend_from_slice(self);
	// 	new
	// }

	#[track_caller]
	fn clone_in<A2: Allocator>(&self, alloc: A2) -> Self::Cloned<A2> {
		<[T] as crate::slice::AllocSliceExt<T>>::to_vec_in(&**self, alloc)
	}
}

/// The hash of a vector is the same as that of the corresponding slice,
/// as required by the `core::borrow::Borrow` implementation.
///
/// ```
/// use std::hash::BuildHasher;
///
/// let b = std::hash::RandomState::new();
/// let v: Vec<u8> = vec![0xa8, 0x3c, 0x09];
/// let s: &[u8] = &[0xa8, 0x3c, 0x09];
/// assert_eq!(b.hash_one(v), b.hash_one(s));
/// ```
impl<T: Hash, A: Allocator> Hash for Vec<T, A> {
	#[inline]
	fn hash<H: Hasher>(&self, state: &mut H) { Hash::hash(&**self, state) }
}

impl<T, A: Allocator> ops::Deref for Vec<T, A> {
	type Target = [T];

	#[inline]
	fn deref(&self) -> &[T] { unsafe { slice::from_raw_parts(self.as_ptr(), self.len) } }
}

impl<T, A: Allocator> ops::DerefMut for Vec<T, A> {
	#[inline]
	fn deref_mut(&mut self) -> &mut [T] { unsafe { slice::from_raw_parts_mut(self.as_mut_ptr(), self.len) } }
}

impl<T, I: SliceIndex<[T]>, A: Allocator> Index<I> for Vec<T, A> {
	type Output = I::Output;

	#[inline]
	fn index(&self, index: I) -> &Self::Output { Index::index(&**self, index) }
}

impl<T, I: SliceIndex<[T]>, A: Allocator> IndexMut<I> for Vec<T, A> {
	#[inline]
	fn index_mut(&mut self, index: I) -> &mut Self::Output { IndexMut::index_mut(&mut **self, index) }
}

impl<T, A: Allocator> FromIteratorIn<T> for Vec<T, A> {
	type Alloc = A;

	#[inline]
	#[track_caller]
	fn from_iter_in<I: IntoIterator<Item = T>>(iter: I, alloc: Self::Alloc) -> Self {
		let mut vec = Vec::new_in(alloc);
		vec.extend(iter);
		vec
	}
}

#[cfg(not(no_global_oom_handling))]
impl<T, A: Allocator + Default> FromIterator<T> for Vec<T, A> {
	#[inline]
	#[track_caller]
	fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Vec<T, A> { Self::from_iter_in(iter, A::default()) }
}

impl<T, A: Allocator> IntoIterator for Vec<T, A> {
	type Item = T;
	type IntoIter = IntoIter<T, A>;

	/// Creates a consuming iterator, that is, one that moves each value out of
	/// the vector (from start to end). The vector cannot be used after calling
	/// this.
	///
	/// # Examples
	///
	/// ```
	/// let v = vec!["a".to_string(), "b".to_string()];
	/// let mut v_iter = v.into_iter();
	///
	/// let first_element: Option<String> = v_iter.next();
	///
	/// assert_eq!(first_element, Some("a".to_string()));
	/// assert_eq!(v_iter.next(), Some("b".to_string()));
	/// assert_eq!(v_iter.next(), None);
	/// ```
	#[inline(always)]
	fn into_iter(self) -> Self::IntoIter {
		unsafe {
			let me = ManuallyDrop::new(self);
			let alloc = ManuallyDrop::new(ptr::read(me.allocator()));
			let buf = me.buf.non_null();
			let begin = buf.as_ptr();
			let end = if T::IS_ZST { begin.wrapping_byte_add(me.len()) } else { begin.add(me.len()) as *const T };

			IntoIter {
				buf,
				phantom: PhantomData,
				cap: me.capacity(),
				alloc,
				ptr: buf,
				end,
			}
		}
	}
}

impl<'a, T, A: Allocator> IntoIterator for &'a Vec<T, A> {
	type Item = &'a T;
	type IntoIter = slice::Iter<'a, T>;

	#[inline(always)]
	fn into_iter(self) -> Self::IntoIter { self.iter() }
}

impl<'a, T, A: Allocator> IntoIterator for &'a mut Vec<T, A> {
	type Item = &'a mut T;
	type IntoIter = slice::IterMut<'a, T>;

	fn into_iter(self) -> Self::IntoIter { self.iter_mut() }
}

#[cfg(not(no_global_oom_handling))]
impl<T, A: Allocator> Extend<T> for Vec<T, A> {
	#[inline(always)]
	fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
		// This is the case for a general iter.
		//
		// This function should be the moral equivalent of:
		//
		//      for item in iter {
		//          self.push(item);
		//      }

		let mut iter = iter.into_iter();
		while let Some(element) = iter.next() {
			let len = self.len();
			if len == self.capacity() {
				let (lower, _) = iter.size_hint();
				self.reserve(lower.saturating_add(1));
			}
			unsafe {
				ptr::write(self.as_mut_ptr().add(len), element);
				// Since next() executes user code which can panic we have to bump the length
				// after each step.
				// NB can't overflow since we would have had to alloc the address space
				self.set_len(len + 1);
			}
		}
	}
}

impl<T, A: Allocator> Vec<T, A> {
	// leaf method to which various SpecFrom/SpecExtend implementations delegate when
	// they have no further optimizations to apply
	#[cfg(not(no_global_oom_handling))]
	#[track_caller]
	fn extend_desugared<I: Iterator<Item = T>>(&mut self, mut iterator: I) {
		// This is the case for a general iterator.
		//
		// This function should be the moral equivalent of:
		//
		//      for item in iterator {
		//          self.push(item);
		//      }
		while let Some(element) = iterator.next() {
			let len = self.len();
			if len == self.capacity() {
				let (lower, _) = iterator.size_hint();
				self.reserve(lower.saturating_add(1));
			}
			unsafe {
				ptr::write(self.as_mut_ptr().add(len), element);
				// Since next() executes user code which can panic we have to bump the length
				// after each step.
				// NB can't overflow since we would have had to alloc the address space
				self.set_len(len + 1);
			}
		}
	}

	// specific extend for `TrustedLen` iterators, called both by the specializations
	// and internal places where resolving specialization makes compilation slower
	#[cfg(not(no_global_oom_handling))]
	#[track_caller]
	// TODO: When `TrustedLen` is stabilized, change interator to `impl TrustedLen<Item = T>`
	fn extend_trusted(&mut self, iterator: core::iter::Take<impl Iterator<Item = T>>) {
		let (low, high) = iterator.size_hint();
		if let Some(additional) = high {
			debug_assert_eq!(
				low,
				additional,
				"TrustedLen iterator's size hint is not exact: {:?}",
				(low, high)
			);
			self.reserve(additional);
			unsafe {
				let ptr = self.as_mut_ptr();
				let mut local_len = SetLenOnDrop::new(&mut self.len);
				iterator.for_each(move |element| {
					ptr::write(ptr.add(local_len.current_len()), element);
					// Since the loop executes user code which can panic we have to update
					// the length every step to correctly drop what we've written.
					// NB can't overflow since we would have had to alloc the address space
					local_len.increment_len(1);
				});
			}
		} else {
			// Per TrustedLen contract a `None` upper bound means that the iterator length
			// truly exceeds usize::MAX, which would eventually lead to a capacity overflow anyway.
			// Since the other branch already panics eagerly (via `reserve()`) we do the same here.
			// This avoids additional codegen for a fallback code path which would eventually
			// panic anyway.
			panic!("capacity overflow");
		}
	}

	/// Creates a splicing iterator that replaces the specified range in the vector
	/// with the given `replace_with` iterator and yields the removed items.
	/// `replace_with` does not need to be the same length as `range`.
	///
	/// `range` is removed even if the iterator is not consumed until the end.
	///
	/// It is unspecified how many elements are removed from the vector
	/// if the `Splice` value is leaked.
	///
	/// The input iterator `replace_with` is only consumed when the `Splice` value is dropped.
	///
	/// This is optimal if:
	///
	/// * The tail (elements in the vector after `range`) is empty,
	/// * or `replace_with` yields fewer or equal elements than `range`’s length
	/// * or the lower bound of its `size_hint()` is exact.
	///
	/// Otherwise, a temporary vector is allocated and the tail is moved twice.
	///
	/// # Panics
	///
	/// Panics if the starting point is greater than the end point or if
	/// the end point is greater than the length of the vector.
	///
	/// # Examples
	///
	/// ```
	/// let mut v = vec![1, 2, 3, 4];
	/// let new = [7, 8, 9];
	/// let u: Vec<_> = v.splice(1..3, new).collect();
	/// assert_eq!(v, &[1, 7, 8, 9, 4]);
	/// assert_eq!(u, &[2, 3]);
	/// ```
	#[cfg(not(no_global_oom_handling))]
	#[inline]
	pub fn splice<R, I>(&mut self, range: R, replace_with: I) -> Splice<'_, I::IntoIter, A>
	where
		R: RangeBounds<usize>,
		I: IntoIterator<Item = T>,
	{
		Splice {
			drain: self.drain(range),
			replace_with: replace_with.into_iter(),
		}
	}

	/// Creates an iterator which uses a closure to determine if element in the range should be removed.
	///
	/// If the closure returns true, then the element is removed and yielded.
	/// If the closure returns false, the element will remain in the vector and will not be yielded
	/// by the iterator.
	///
	/// Only elements that fall in the provided range are considered for extraction, but any elements
	/// after the range will still have to be moved if any element has been extracted.
	///
	/// If the returned `ExtractIf` is not exhausted, e.g. because it is dropped without iterating
	/// or the iteration short-circuits, then the remaining elements will be retained.
	/// Use [`retain`] with a negated predicate if you do not need the returned iterator.
	///
	/// [`retain`]: Vec::retain
	///
	/// Using this method is equivalent to the following code:
	///
	/// ```
	/// # use std::cmp::min;
	/// # let some_predicate = |x: &mut i32| { *x == 2 || *x == 3 || *x == 6 };
	/// # let mut vec = vec![1, 2, 3, 4, 5, 6];
	/// # let range = 1..4;
	/// let mut i = range.start;
	/// while i < min(vec.len(), range.end) {
	///     if some_predicate(&mut vec[i]) {
	///         let val = vec.remove(i);
	///         // your code here
	///     } else {
	///         i += 1;
	///     }
	/// }
	///
	/// # assert_eq!(vec, vec![1, 4, 5]);
	/// ```
	///
	/// But `extract_if` is easier to use. `extract_if` is also more efficient,
	/// because it can backshift the elements of the array in bulk.
	///
	/// Note that `extract_if` also lets you mutate the elements passed to the filter closure,
	/// regardless of whether you choose to keep or remove them.
	///
	/// # Panics
	///
	/// If `range` is out of bounds.
	///
	/// # Examples
	///
	/// Splitting an array into evens and odds, reusing the original allocation:
	///
	/// ```
	/// #![feature(extract_if)]
	/// let mut numbers = vec![1, 2, 3, 4, 5, 6, 8, 9, 11, 13, 14, 15];
	///
	/// let evens = numbers.extract_if(.., |x| *x % 2 == 0).collect::<Vec<_>>();
	/// let odds = numbers;
	///
	/// assert_eq!(evens, vec![2, 4, 6, 8, 14]);
	/// assert_eq!(odds, vec![1, 3, 5, 9, 11, 13, 15]);
	/// ```
	///
	/// Using the range argument to only process a part of the vector:
	///
	/// ```
	/// #![feature(extract_if)]
	/// let mut items = vec![0, 0, 0, 0, 0, 0, 0, 1, 2, 1, 2, 1, 2];
	/// let ones = items.extract_if(7.., |x| *x == 1).collect::<Vec<_>>();
	/// assert_eq!(items, vec![0, 0, 0, 0, 0, 0, 0, 2, 2, 2]);
	/// assert_eq!(ones.len(), 3);
	/// ```
	pub fn extract_if<F, R>(&mut self, range: R, filter: F) -> ExtractIf<'_, T, F, A>
	where
		F: FnMut(&mut T) -> bool,
		R: RangeBounds<usize>,
	{
		ExtractIf::new(self, filter, range)
	}
}

/// Extend implementation that copies elements out of references before pushing them onto the Vec.
///
/// This implementation is specialized for slice iterators, where it uses [`copy_from_slice`] to
/// append the entire slice at once.
///
/// [`copy_from_slice`]: slice::copy_from_slice
#[cfg(not(no_global_oom_handling))]
impl<'a, T: Copy + 'a, A: Allocator> Extend<&'a T> for Vec<T, A> {
	#[track_caller]
	fn extend<I: IntoIterator<Item = &'a T>>(&mut self, iter: I) { self.spec_extend(iter.into_iter()) }

	// #[inline]
	// #[track_caller]
	// fn extend_one(&mut self, &item: &'a T) { self.push(item); }

	// #[inline]
	// #[track_caller]
	// fn extend_reserve(&mut self, additional: usize) { self.reserve(additional); }

	// #[inline]
	// unsafe fn extend_one_unchecked(&mut self, &item: &'a T) {
	// 	// SAFETY: Our preconditions ensure the space has been reserved, and `extend_reserve` is implemented correctly.
	// 	unsafe {
	// 		let len = self.len();
	// 		ptr::write(self.as_mut_ptr().add(len), item);
	// 		self.set_len(len + 1);
	// 	}
	// }
}

/// Implements comparison of vectors, [lexicographically](Ord#lexicographical-comparison).
impl<T, A1, A2> PartialOrd<Vec<T, A2>> for Vec<T, A1>
where
	T: PartialOrd,
	A1: Allocator,
	A2: Allocator,
{
	#[inline]
	fn partial_cmp(&self, other: &Vec<T, A2>) -> Option<Ordering> { PartialOrd::partial_cmp(&**self, &**other) }
}

impl<T: Eq, A: Allocator> Eq for Vec<T, A> {}

/// Implements ordering of vectors, [lexicographically](Ord#lexicographical-comparison).
impl<T: Ord, A: Allocator> Ord for Vec<T, A> {
	#[inline]
	fn cmp(&self, other: &Self) -> Ordering { Ord::cmp(&**self, &**other) }
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone> From<&[T]> for Vec<T> {
	/// Allocates a `Vec<T>` and fills it by cloning `s`'s items.
	///
	/// # Examples
	///
	/// ```
	/// assert_eq!(Vec::from(&[1, 2, 3][..]), vec![1, 2, 3]);
	/// ```
	#[track_caller]
	fn from(s: &[T]) -> Vec<T> { <[T] as AllocSliceExt<T>>::to_vec(s) }
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone> From<&mut [T]> for Vec<T> {
	/// Allocates a `Vec<T>` and fills it by cloning `s`'s items.
	///
	/// # Examples
	///
	/// ```
	/// assert_eq!(Vec::from(&mut [1, 2, 3][..]), vec![1, 2, 3]);
	/// ```
	#[track_caller]
	fn from(s: &mut [T]) -> Vec<T> { <[T] as AllocSliceExt<T>>::to_vec(s) }
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, const N: usize> From<&[T; N]> for Vec<T> {
	/// Allocates a `Vec<T>` and fills it by cloning `s`'s items.
	///
	/// # Examples
	///
	/// ```
	/// assert_eq!(Vec::from(&[1, 2, 3]), vec![1, 2, 3]);
	/// ```
	#[track_caller]
	fn from(s: &[T; N]) -> Vec<T> { Self::from(s.as_slice()) }
}

#[cfg(not(no_global_oom_handling))]
impl<T: Clone, const N: usize> From<&mut [T; N]> for Vec<T> {
	/// Allocates a `Vec<T>` and fills it by cloning `s`'s items.
	///
	/// # Examples
	///
	/// ```
	/// assert_eq!(Vec::from(&mut [1, 2, 3]), vec![1, 2, 3]);
	/// ```
	#[track_caller]
	fn from(s: &mut [T; N]) -> Vec<T> { Self::from(s.as_mut_slice()) }
}

#[cfg(not(no_global_oom_handling))]
impl<T, const N: usize> From<[T; N]> for Vec<T> {
	/// Allocates a `Vec<T>` and moves `s`'s items into it.
	///
	/// # Examples
	///
	/// ```
	/// assert_eq!(Vec::from([1, 2, 3]), vec![1, 2, 3]);
	/// ```
	#[track_caller]
	fn from(s: [T; N]) -> Vec<T> { Box::<[T]>::into_vec(crate::cast_dyn!(Box::new(s))) }
}

impl<'a, T, A: Allocator + Default> From<Cow<'a, [T], A>> for Vec<T, A>
where
	[T]: ToOwnedIn<Owned<A> = Vec<T, A>>,
{
	/// Converts a clone-on-write slice into a vector.
	///
	/// If `s` already owns a `Vec<T>`, it will be returned directly.
	/// If `s` is borrowing a slice, a new `Vec<T>` will be allocated and
	/// filled by cloning `s`'s items into it.
	///
	/// # Examples
	///
	/// ```
	/// # use std::borrow::Cow;
	/// let o: Cow<'_, [i32]> = Cow::Owned(vec![1, 2, 3]);
	/// let b: Cow<'_, [i32]> = Cow::Borrowed(&[1, 2, 3]);
	/// assert_eq!(Vec::from(o), Vec::from(b));
	/// ```
	#[track_caller]
	fn from(s: Cow<'a, [T], A>) -> Vec<T, A> { s.into_owned_in(A::default()) }
}

impl<T, A: Allocator> From<Box<[T], A>> for Vec<T, A> {
	/// Converts a boxed slice into a vector by transferring ownership of
	/// the existing heap allocation.
	///
	/// # Examples
	///
	/// ```
	/// let b: Box<[i32]> = vec![1, 2, 3].into_boxed_slice();
	/// assert_eq!(Vec::from(b), vec![1, 2, 3]);
	/// ```
	fn from(s: Box<[T], A>) -> Self { s.into_vec() }
}

#[cfg(not(no_global_oom_handling))]
impl<T, A: Allocator> From<Vec<T, A>> for Box<[T], A> {
	/// Converts a vector into a boxed slice.
	///
	/// Before doing the conversion, this method discards excess capacity like [`Vec::shrink_to_fit`].
	///
	/// [owned slice]: Box
	/// [`Vec::shrink_to_fit`]: Vec::shrink_to_fit
	///
	/// # Examples
	///
	/// ```
	/// assert_eq!(Box::from(vec![1, 2, 3]), vec![1, 2, 3].into_boxed_slice());
	/// ```
	///
	/// Any excess capacity is removed:
	/// ```
	/// let mut vec = Vec::with_capacity(10);
	/// vec.extend([1, 2, 3]);
	///
	/// assert_eq!(Box::from(vec), vec![1, 2, 3].into_boxed_slice());
	/// ```
	#[track_caller]
	fn from(v: Vec<T, A>) -> Self { v.into_boxed_slice() }
}

#[cfg(not(no_global_oom_handling))]
impl From<&str> for Vec<u8> {
	/// Allocates a `Vec<u8>` and fills it with a UTF-8 string.
	///
	/// # Examples
	///
	/// ```
	/// assert_eq!(Vec::from("123"), vec![b'1', b'2', b'3']);
	/// ```
	#[track_caller]
	fn from(s: &str) -> Vec<u8> { From::from(s.as_bytes()) }
}

impl<T, A: Allocator, const N: usize> TryFrom<Vec<T, A>> for [T; N] {
	type Error = Vec<T, A>;

	/// Gets the entire contents of the `Vec<T>` as an array,
	/// if its size exactly matches that of the requested array.
	///
	/// # Examples
	///
	/// ```
	/// assert_eq!(vec![1, 2, 3].try_into(), Ok([1, 2, 3]));
	/// assert_eq!(<Vec<i32>>::new().try_into(), Ok([]));
	/// ```
	///
	/// If the length doesn't match, the input comes back in `Err`:
	/// ```
	/// let r: Result<[i32; 4], _> = (0..10).collect::<Vec<_>>().try_into();
	/// assert_eq!(r, Err(vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9]));
	/// ```
	///
	/// If you're fine with just getting a prefix of the `Vec<T>`,
	/// you can call [`.truncate(N)`](Vec::truncate) first.
	/// ```
	/// let mut v = String::from("hello world").into_bytes();
	/// v.sort();
	/// v.truncate(2);
	/// let [a, b]: [_; 2] = v.try_into().unwrap();
	/// assert_eq!(a, b' ');
	/// assert_eq!(b, b'd');
	/// ```
	fn try_from(mut vec: Vec<T, A>) -> Result<[T; N], Vec<T, A>> {
		if vec.len() != N {
			return Err(vec);
		}

		// SAFETY: `.set_len(0)` is always sound.
		unsafe { vec.set_len(0) };

		// SAFETY: A `Vec`'s pointer is always aligned properly, and
		// the alignment the array needs is the same as the items.
		// We checked earlier that we have sufficient items.
		// The items will not double-drop as the `set_len`
		// tells the `Vec` not to also drop them.
		let array = unsafe { ptr::read(vec.as_ptr() as *const [T; N]) };
		Ok(array)
	}
}

#[doc(hidden)]
#[cfg(not(no_global_oom_handling))]
// #[cfg_attr(not(test), rustc_diagnostic_item = "vec_from_elem")]
#[track_caller]
pub fn from_elem<T: Clone>(elem: T, n: usize) -> Vec<T> { <T as SpecFromElem>::from_elem(elem, n, Global) }

#[doc(hidden)]
#[cfg(not(no_global_oom_handling))]
#[track_caller]
pub fn from_elem_in<T: Clone, A: Allocator>(elem: T, n: usize, alloc: A) -> Vec<T, A> {
	<T as SpecFromElem>::from_elem(elem, n, alloc)
}

// Set the length of the vec when the `SetLenOnDrop` value goes out of scope.
//
// The idea is: The length field in SetLenOnDrop is a local variable
// that the optimizer will see does not alias with any stores through the Vec's data
// pointer. This is a workaround for alias analysis issue #32155
pub(super) struct SetLenOnDrop<'a> {
	len: &'a mut usize,
	local_len: usize,
}

impl<'a> SetLenOnDrop<'a> {
	#[inline]
	pub(super) fn new(len: &'a mut usize) -> Self { SetLenOnDrop { local_len: *len, len } }

	#[inline]
	pub(super) fn increment_len(&mut self, increment: usize) { self.local_len += increment; }

	#[inline]
	pub(super) fn current_len(&self) -> usize { self.local_len }
}

impl Drop for SetLenOnDrop<'_> {
	#[inline]
	fn drop(&mut self) { *self.len = self.local_len; }
}
