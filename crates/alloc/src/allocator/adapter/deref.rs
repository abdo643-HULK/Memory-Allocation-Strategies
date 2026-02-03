use saga_core::{
	alloc::Layout,
	num::NonZero,
	ops::{Deref, DerefMut},
	ptr::NonNull,
};

use alloc::{rc::Rc, sync::Arc};

use saga_core::alloc::{AllocError, Allocator};

use crate::{Owning, Resettable, Usage};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DerefAdapter<T> {
	allocator: T,
}

impl<T> DerefAdapter<T> {
	pub const fn new(allocator: T) -> Self { Self { allocator } }
}

impl<T> DerefAdapter<Rc<T>> {
	pub fn get_mut(&mut self) -> Option<&mut T> { Rc::get_mut(&mut self.allocator) }
}

impl<T> DerefAdapter<Arc<T>> {
	pub fn get_mut(&mut self) -> Option<&mut T> { Arc::get_mut(&mut self.allocator) }
}

#[cfg(feature = "std")]
impl<T> DerefAdapter<std::sync::Mutex<T>> {
	pub fn get_mut(&mut self) -> Result<&mut T, std::sync::PoisonError<&mut T>> {
		std::sync::Mutex::get_mut(&mut self.allocator)
	}
}

impl<T: Deref> Deref for DerefAdapter<T> {
	type Target = T::Target;

	#[inline(always)]
	fn deref(&self) -> &Self::Target { &self.allocator }
}

impl<T: DerefMut> DerefMut for DerefAdapter<T> {
	#[inline(always)]
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.allocator }
}

unsafe impl<T: Deref> Allocator for DerefAdapter<T>
where
	T::Target: Allocator,
{
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocator.allocate(layout) }

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator.allocate_zeroed(layout)
	}

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.allocator.deallocate(ptr, layout) } }

	#[inline]
	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.allocator.resize(ptr, layout, new_size) }
	}

	#[inline]
	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.allocator.resize_zeroed(ptr, layout, new_size) }
	}

	#[inline]
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.allocator.reallocate(ptr, old_layout, new_layout) }
	}

	#[inline]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.allocator.reallocate_zeroed(ptr, old_layout, new_layout) }
	}
}

impl<T> Resettable for DerefAdapter<T>
where
	T: Deref + DerefMut,
	T::Target: Resettable,
{
	#[inline]
	fn reset(&mut self, mode: crate::allocator::ResetHint) -> Result<(), crate::allocator::Unsupported> {
		self.allocator.reset(mode)
	}

	#[inline]
	unsafe fn reset_unchecked(&self, mode: crate::allocator::ResetHint) -> Result<(), crate::allocator::Unsupported> {
		unsafe { self.allocator.reset_unchecked(mode) }
	}
}

impl<T> Owning for DerefAdapter<T>
where
	T: Deref,
	T::Target: Owning,
{
	#[inline]
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool { self.allocator.owns(ptr, layout) }
}

impl<T> Usage for DerefAdapter<T>
where
	T: Deref,
	T::Target: Usage,
{
	#[inline]
	fn capacity(&self) -> usize { self.allocator.capacity() }

	#[inline]
	fn remaining(&self) -> usize { self.allocator.remaining() }

	#[inline]
	fn used(&self) -> usize { self.allocator.used() }
}
