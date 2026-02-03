use core::{
	fmt::Display,
	ptr::{self, NonNull},
};

use std_alloc::alloc::{alloc, alloc_zeroed, dealloc, realloc};

use super::{AllocError, Allocator, Layout};

/// The global memory allocator.
///
/// This type implements the [`Allocator`] trait by forwarding calls
/// to the allocator registered with the `#[global_allocator]` attribute
/// if there is one, or the `std` crate’s default.
///
/// Note: while this type is unstable, the functionality it provides can be
/// accessed through the [free functions in `alloc`](crate#functions).
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Global;

static_assertions::assert_impl_all!(Global: Allocator, Send, Sync, Clone, Copy);

impl Global {
	#[inline(always)]
	fn alloc_impl(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		match layout.size() {
			0 => Ok(NonNull::slice_from_raw_parts(NonNull::dangling(), 0)),
			// SAFETY: `layout` is non-zero in size,
			size => unsafe {
				let raw_ptr = if zeroed { alloc_zeroed(layout) } else { alloc(layout) };
				let ptr = NonNull::new(raw_ptr).ok_or(AllocError)?;
				Ok(NonNull::slice_from_raw_parts(ptr, size))
			},
		}
	}

	// SAFETY: Same as `Allocator::grow`
	#[inline(always)]
	unsafe fn realloc_impl(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError> {
		match (old_layout.size(), new_layout.size()) {
			(old_size, new_size) if old_size == new_size => Ok(NonNull::slice_from_raw_parts(ptr, old_size)),
			(old_size, new_size) if new_size > old_size => {
				match old_layout.size() {
					0 => self.alloc_impl(new_layout, zeroed),
					// SAFETY: `new_size` is non-zero as `old_size` is greater than or equal to `new_size`
					// as required by safety conditions. Other conditions must be upheld by the caller
					old_size if old_layout.align() == new_layout.align() => unsafe {
						let new_size = new_layout.size();
						// `realloc` probably checks for `new_layout.size() >= old_layout.size()` or something similar.
						core::hint::assert_unchecked(new_size >= old_size);

						let raw_ptr = realloc(ptr.as_ptr(), old_layout, new_size);
						let ptr = NonNull::new(raw_ptr).ok_or(AllocError)?;
						if zeroed {
							raw_ptr.add(old_size).write_bytes(0, new_size - old_size);
						}

						Ok(NonNull::slice_from_raw_parts(ptr, new_size))
					},
					// SAFETY: because `new_layout.size()` must be greater than or equal to `old_size`,
					// both the old and new memory allocation are valid for reads and writes for `old_size`
					// bytes. Also, because the old allocation wasn't yet deallocated, it cannot overlap
					// `new_ptr`. Thus, the call to `copy_nonoverlapping` is safe. The safety contract
					// for `dealloc` must be upheld by the caller.
					old_size => unsafe {
						let new_ptr = self.alloc_impl(new_layout, zeroed)?;
						ptr::copy_nonoverlapping(ptr.as_ptr(), new_ptr.as_ptr().cast(), old_size);
						self.deallocate(ptr, old_layout);
						Ok(new_ptr)
					},
				}
			},
			(_, new_size) => {
				match new_size {
					// SAFETY: conditions must be upheld by the caller
					0 => unsafe {
						self.deallocate(ptr, old_layout);
						Ok(NonNull::slice_from_raw_parts(NonNull::dangling(), 0))
					},
					// SAFETY: `new_size` is non-zero. Other conditions must be upheld by the caller
					new_size if old_layout.align() == new_layout.align() => unsafe {
						// `realloc` probably checks for `new_layout.size() <= old_layout.size()` or something similar.
						core::hint::assert_unchecked(new_layout.size() <= old_layout.size());

						let raw_ptr = realloc(ptr.as_ptr(), old_layout, new_size);
						let ptr = NonNull::new(raw_ptr).ok_or(AllocError)?;
						Ok(NonNull::slice_from_raw_parts(ptr, new_size))
					},
					// SAFETY: because `new_size` must be smaller than or equal to `old_layout.size()`,
					// both the old and new memory allocation are valid for reads and writes for `new_size`
					// bytes. Also, because the old allocation wasn't yet deallocated, it cannot overlap
					// `new_ptr`. Thus, the call to `copy_nonoverlapping` is safe. The safety contract
					// for `dealloc` must be upheld by the caller.
					new_size => unsafe {
						let new_ptr = self.alloc_impl(new_layout, false)?;
						ptr::copy_nonoverlapping(ptr.as_ptr(), new_ptr.as_ptr().cast(), new_size);
						self.deallocate(ptr, old_layout);
						Ok(new_ptr)
					},
				}
			},
		}
	}
}

unsafe impl Allocator for Global {
	#[inline(always)]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.alloc_impl(layout, false) }

	#[inline(always)]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.alloc_impl(layout, true) }

	#[inline(always)]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		if layout.size() != 0 {
			// SAFETY: `layout` is non-zero in size,
			// other conditions must be upheld by the caller
			unsafe { dealloc(ptr.as_ptr(), layout) }
		}
	}

	#[inline(always)]
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		// SAFETY: all conditions must be upheld by the caller
		unsafe { self.realloc_impl(ptr, old_layout, new_layout, false) }
	}

	#[inline(always)]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		// SAFETY: all conditions must be upheld by the caller
		unsafe { self.realloc_impl(ptr, old_layout, new_layout, true) }
	}
}

impl Display for Global {
	#[inline(always)]
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { write!(f, "Global") }
}
