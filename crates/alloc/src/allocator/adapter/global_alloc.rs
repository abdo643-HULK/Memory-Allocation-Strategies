use saga_core::{
	alloc::{GlobalAlloc, Layout},
	ops::{Deref, DerefMut},
	ptr::{self, NonNull},
};

use saga_core::alloc::Allocator;

pub struct GlobalAllocAdapter<A>(pub A);

impl<A> Deref for GlobalAllocAdapter<A> {
	type Target = A;

	#[inline(always)]
	fn deref(&self) -> &Self::Target { &self.0 }
}

impl<A> DerefMut for GlobalAllocAdapter<A> {
	#[inline(always)]
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}

unsafe impl<A: Allocator> GlobalAlloc for GlobalAllocAdapter<A> {
	#[inline(always)]
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		self.0
			.allocate(layout)
			.map(|ptr| ptr.as_ptr().cast())
			.unwrap_or(ptr::null_mut())
	}

	#[inline(always)]
	unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
		self.0
			.allocate_zeroed(layout)
			.map(|ptr| ptr.as_ptr().cast())
			.unwrap_or(ptr::null_mut())
	}

	#[inline(always)]
	unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
		debug_assert!(ptr.is_null(), "deallocating a null pointer is UB");
		unsafe { core::hint::assert_unchecked(!ptr.is_null()) };
		unsafe { self.0.deallocate(NonNull::new_unchecked(ptr), layout) }
	}

	#[inline(always)]
	unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
		debug_assert!(ptr.is_null(), "reallocating a null pointer is UB");
		unsafe { core::hint::assert_unchecked(!ptr.is_null()) };

		let old_layout = layout;
		let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };

		unsafe {
			self.0
				.reallocate(NonNull::new_unchecked(ptr), old_layout, new_layout)
				.map(|ptr| ptr.as_ptr().cast())
				.unwrap_or(ptr::null_mut())
		}
	}
}
