use saga_core::{alloc::Layout, ptr::NonNull};

use crate::allocator::{
	ZstAwareAllocator,
	std_allocator::{StdAllocError, StdAllocator},
};

pub struct StdAllocatorAdapter<A>(pub ZstAwareAllocator<A>);

unsafe impl<A: crate::Allocator> StdAllocator for StdAllocatorAdapter<A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, StdAllocError> {
		self.0.allocate(layout).map_err(|_| StdAllocError)
	}

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, StdAllocError> {
		self.0.allocate_zeroed(layout).map_err(|_| StdAllocError)
	}

	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, StdAllocError> {
		unsafe { self.0.grow(ptr, old_layout, new_layout).map_err(|_| StdAllocError) }
	}

	unsafe fn grow_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, StdAllocError> {
		unsafe { self.0.grow_zeroed(ptr, old_layout, new_layout).map_err(|_| StdAllocError) }
	}

	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, StdAllocError> {
		unsafe { self.0.shrink(ptr, old_layout, new_layout).map_err(|_| StdAllocError) }
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.0.deallocate(ptr, layout) }; }
}
