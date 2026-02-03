use saga_core::{alloc::Layout, cell::Cell, ptr::NonNull};

use saga_core::alloc::{AllocError, Allocator};

use crate::{Owning, Resettable, Usage, allocator::ResetHint, delegate_owning, delegate_resettable, delegate_usage};

#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Fuse<A> {
	pub parent: A,
	oom: Cell<bool>,
}

impl<A> Fuse<A> {
	#[inline]
	pub const fn new(alloc: A) -> Self {
		Self {
			parent: alloc,
			oom: Cell::new(false),
		}
	}

	#[inline]
	pub const fn is_oom(&self) -> bool { self.oom.get() }

	#[inline]
	pub fn into_inner(self) -> A { self.parent }
}

unsafe impl<A: Allocator> Allocator for Fuse<A> {
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		match self.oom.get().then_some(&self.parent) {
			Some(alloc) => alloc.allocate(layout),
			None => Err(AllocError),
		}
	}

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		match self.oom.get().then_some(&self.parent) {
			Some(alloc) => alloc.allocate_zeroed(layout),
			None => Err(AllocError),
		}
	}

	#[inline]
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		match self.oom.get().then_some(&self.parent) {
			Some(alloc) => unsafe { alloc.reallocate(ptr, old_layout, new_layout) },
			None => Err(AllocError),
		}
	}

	#[inline]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		match self.oom.get().then_some(&self.parent) {
			Some(alloc) => unsafe { alloc.reallocate_zeroed(ptr, old_layout, new_layout) },
			None => Err(AllocError),
		}
	}

	#[inline]
	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		match self.oom.get().then_some(&self.parent) {
			Some(alloc) => unsafe { alloc.resize(ptr, layout, new_size) },
			None => Err(AllocError),
		}
	}

	#[inline]
	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		match self.oom.get().then_some(&self.parent) {
			Some(alloc) => unsafe { alloc.resize_zeroed(ptr, layout, new_size) },
			None => Err(AllocError),
		}
	}

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.parent.deallocate(ptr, layout) } }
}

impl<A: Owning> Owning for Fuse<A> {
	delegate_owning!(parent);
}

impl<A: Usage> Usage for Fuse<A> {
	delegate_usage!(parent);
}

impl<A: Resettable> Resettable for Fuse<A> {
	delegate_resettable!(parent);
}
