use saga_core::{alloc::Layout, num::NonZero, ptr::NonNull};

use saga_core::{alloc::AllocError, slice};

use crate::{Owning, Resettable, Usage, delegate_owning, delegate_resettable, delegate_usage};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Quantizer<A, F> {
	pub allocator: A,
	pub rounding: F,
}

impl<A, F> Quantizer<A, F> {
	#[inline]
	pub const fn new(allocator: A, rounding: F) -> Self { Self { allocator, rounding } }

	#[inline]
	pub fn into_parts(self) -> (A, F) { (self.allocator, self.rounding) }
}

impl<A, F> Quantizer<A, F>
where
	F: Fn(Layout) -> Layout,
{
	fn good_alloc_layout(&self, layout: Layout) -> Layout {
		let result = (self.rounding)(layout);

		assert!(result.size() >= layout.size(), "Rounding function must not reduce size");
		assert!(
			result.align() >= layout.align(),
			"Rounding function must not reduce alignment"
		);

		result
	}
}

impl<A, F> Quantizer<A, F>
where
	A: super::Allocator,
	F: Fn(Layout) -> Layout,
{
	/// Expands or shrinks allocated block to an allocated size of `good_alloc_layout(new_layout)`.
	/// Expansion/Shrinking occurs in place under the conditions required by `resize`.
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError> {
		let Some(new_size) = NonZero::new(new_layout.size()) else {
			// Deallocation case
			unsafe { self.allocator.deallocate(ptr, old_layout) };
			return Ok(NonNull::from(slice::empty()));
		};

		if new_layout.align() <= old_layout.align() && unsafe { self.resize(ptr, old_layout, new_size, zeroed) }.is_ok()
		{
			return Ok(NonNull::slice_from_raw_parts(ptr.cast::<u8>(), new_size.get()));
		}

		let actual_layout = self.good_alloc_layout(old_layout);
		let actual_new_layout = self.good_alloc_layout(new_layout);

		// Are the lengths within the same quantum?
		if actual_layout.size() == actual_new_layout.size() && new_layout.align() <= old_layout.align() {
			// Reallocation (whether up or down) will be done in place
			return Ok(NonNull::slice_from_raw_parts(ptr.cast::<u8>(), new_size.get()));
		}

		// Defer to parent (or global) with quantized size
		let ptr = match zeroed {
			true => unsafe { self.allocator.reallocate_zeroed(ptr, actual_layout, actual_new_layout) },
			false => unsafe { self.allocator.reallocate(ptr, actual_layout, actual_new_layout) },
		}?;

		Ok(NonNull::slice_from_raw_parts(ptr.cast::<u8>(), new_size.get()))
	}

	/// First checks whether there's enough slack memory preallocated for `ptr`
	/// by evaluating `layout.size() + delta <= good_alloc_layout(layout).size()`. If that's
	/// the case, resize `ptr` in place.
	/// Otherwise, attempts to use `parent.resize` appropriately if present.
	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
		zeroed: bool,
	) -> Result<(), AllocError> {
		debug_assert!(new_size.get() <= isize::MAX as usize, "new size must fit in isize");

		if layout.size() == new_size.get() {
			// No change
			return Ok(());
		}

		let allocated = self.good_alloc_layout(layout);
		let needed_allocation =
			self.good_alloc_layout(unsafe { Layout::from_size_align_unchecked(new_size.get(), layout.align()) });

		debug_assert!(layout.size() <= allocated.size());
		debug_assert!(new_size.get() <= needed_allocation.size());
		debug_assert!(allocated.size() <= needed_allocation.size());

		if allocated.size() == needed_allocation.size() {
			return Ok(());
		}

		match zeroed {
			true => unsafe { self.allocator.resize_zeroed(ptr, allocated, new_size) },
			false => unsafe { self.allocator.resize(ptr, allocated, new_size) },
		}
	}
}

unsafe impl<A: super::Allocator, F> super::Allocator for Quantizer<A, F>
where
	F: Fn(Layout) -> Layout,
{
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator
			.allocate(self.good_alloc_layout(layout))
			.map(|ptr| NonNull::slice_from_raw_parts(ptr.cast::<u8>(), layout.size()))
	}

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator
			.allocate_zeroed(self.good_alloc_layout(layout))
			.map(|ptr| NonNull::slice_from_raw_parts(ptr.cast::<u8>(), layout.size()))
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		unsafe { self.allocator.deallocate(ptr, self.good_alloc_layout(layout)) };
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, false) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, true) }
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size, false) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size, true) }
	}
}

impl<A: Resettable, F> Resettable for Quantizer<A, F> {
	delegate_resettable!(allocator);
}

impl<A: Owning, F> Owning for Quantizer<A, F> {
	delegate_owning!(allocator);
}

impl<A: Usage, F> Usage for Quantizer<A, F> {
	delegate_usage!(allocator);
}
