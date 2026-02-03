use saga_core::{alloc::Layout, num::NonZero, ptr::NonNull};

use crate::{
	AllocError,
	Allocator,
	Owning,
	Resettable,
	Usage,
	allocator::ResetHint,
	delegate_owning,
	delegate_resettable,
	delegate_usage,
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ZeroedAllocator<A> {
	pub parent: A,
}

impl<A> ZeroedAllocator<A> {
	#[inline]
	pub const fn new(parent: A) -> Self { Self { parent } }

	#[inline]
	pub fn into_parent(self) -> A { self.parent }
}

unsafe impl<A: Allocator> Allocator for ZeroedAllocator<A> {
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let ptr = self.parent.allocate(layout)?;
		unsafe { ptr.cast::<u8>().write_bytes(0, layout.size()) };
		Ok(ptr)
	}

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.parent.deallocate(ptr, layout) } }

	#[inline]
	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.parent.resize(ptr, layout, new_size) }?;

		if new_size.get() > layout.size() {
			// zero the new memory
			unsafe { ptr.byte_add(layout.size()).write_bytes(0, new_size.get() - layout.size()) };
		}

		Ok(())
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size) }
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		let new_ptr = unsafe { self.parent.reallocate(ptr, old_layout, new_layout)? };

		if new_layout.size() > old_layout.size() {
			// zero the new memory
			unsafe {
				new_ptr
					.cast::<u8>()
					.byte_add(old_layout.size())
					.write_bytes(0, new_layout.size() - old_layout.size())
			};
		}

		Ok(new_ptr)
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout) }
	}
}

impl<A: Resettable> Resettable for ZeroedAllocator<A> {
	delegate_resettable!(parent);
}

impl<A: Usage> Usage for ZeroedAllocator<A> {
	delegate_usage!(parent);
}

impl<A: Owning> Owning for ZeroedAllocator<A> {
	delegate_owning!(parent);
}

impl<A: Allocator> From<A> for ZeroedAllocator<A> {
	fn from(allocator: A) -> Self { Self::new(allocator) }
}
