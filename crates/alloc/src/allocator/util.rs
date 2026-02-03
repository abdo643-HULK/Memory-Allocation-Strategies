use saga_core::{alloc::Layout, num::NonZero, ptr::NonNull};

use crate::{
	Allocator,
	allocator::{AllocError, AllocResult},
};

// util::debug_panic!(
// 	"This allocator does not support {} in place.",
// 	if GROW { "growing" } else { "shrinking" }
// );

// util::debug_panic!(
// 	"This allocator does not support {}.",
// 	if GROW { "growing" } else { "shrinking" }
// );

#[inline(always)]
pub const fn no_reallocation(ptr: NonNull<u8>, old_layout: Layout, new_layout: Layout) -> AllocResult {
	let _ = (ptr, old_layout, new_layout);
	Err(AllocError)
}

pub const fn no_grow(ptr: NonNull<u8>, old_layout: Layout, new_layout: Layout) -> AllocResult {
	no_reallocation(ptr, old_layout, new_layout)
}

#[inline(always)]
pub const fn no_shrink(ptr: NonNull<u8>, old_layout: Layout, new_layout: Layout) -> AllocResult {
	no_reallocation(ptr, old_layout, new_layout)
}

#[inline(always)]
pub const fn no_deallocate(ptr: NonNull<u8>, layout: Layout) { let _ = (ptr, layout); }

#[inline(always)]
pub const fn no_resize(ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
	let _ = (ptr, layout, new_size);
	Err(AllocError)
}

pub const fn no_grow_in_place(ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
	no_resize(ptr, layout, new_size)
}

pub const fn no_shrink_in_place(ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
	no_resize(ptr, layout, new_size)
}

#[inline(always)]
pub unsafe fn grow(
	allocator: &(impl Allocator + ?Sized),
	ptr: NonNull<u8>,
	old_layout: Layout,
	new_layout: Layout,
) -> AllocResult {
	unsafe {
		core::hint::assert_unchecked(new_layout.size() >= old_layout.size());
		saga_core::alloc::reallocate::<false>(allocator, ptr, old_layout, new_layout)
	}
}

#[inline(always)]
pub unsafe fn grow_zeroed(
	allocator: &(impl Allocator + ?Sized),
	ptr: NonNull<u8>,
	old_layout: Layout,
	new_layout: Layout,
) -> AllocResult {
	unsafe {
		core::hint::assert_unchecked(new_layout.size() >= old_layout.size());
		saga_core::alloc::reallocate::<true>(allocator, ptr, old_layout, new_layout)
	}
}

#[inline(always)]
pub unsafe fn shrink(
	allocator: &(impl Allocator + ?Sized),
	ptr: NonNull<u8>,
	old_layout: Layout,
	new_layout: Layout,
) -> AllocResult {
	unsafe {
		core::hint::assert_unchecked(new_layout.size() <= old_layout.size());
		saga_core::alloc::reallocate::<false>(allocator, ptr, old_layout, new_layout)
	}
}

// endregion: In place resize helpers

type TrackId = u32;

pub struct AllocationTracker {
	file: &'static str,
	line: u32,
	memory_type: &'static str,
	timestamp: u64,
	category: &'static str, // change type to Category
}
