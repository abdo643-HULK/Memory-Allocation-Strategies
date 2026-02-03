use saga_core::{alloc::Layout, num::NonZero, ptr::NonNull};

use saga_core::alloc::{AllocError, Allocator};

use super::cross_allocator_reallocation;
use crate::{Resettable, Usage, allocator::combinator::Owning, delegate_owning, delegate_resettable, delegate_usage};

#[derive(Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Fallback<Primary, Secondary> {
	pub primary: Primary,
	pub secondary: Secondary,
}

impl<P, S> Fallback<P, S> {
	#[inline]
	pub fn new(primary: P, fallback: S) -> Self {
		Self {
			primary,
			secondary: fallback,
		}
	}
}

impl<P: Allocator, S: Allocator> Fallback<P, S> {
	#[inline]
	fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		let primary = match zeroed {
			true => P::allocate,
			false => P::allocate_zeroed,
		};

		match primary(&self.primary, layout) {
			Ok(ptr) => Ok(ptr),
			Err(_) => match zeroed {
				true => self.secondary.allocate_zeroed(layout),
				false => self.secondary.allocate(layout),
			},
		}
	}

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout)
	where
		P: Owning,
	{
		match self.primary.owns(ptr, layout) {
			true => unsafe { self.primary.deallocate(ptr, layout) },
			false => unsafe { self.secondary.deallocate(ptr, layout) },
		}
	}

	#[inline]
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError>
	where
		P: Owning,
	{
		match self.primary.owns(ptr, old_layout) {
			true => match unsafe { self.primary.reallocate(ptr, old_layout, new_layout) } {
				Ok(new_ptr) => Ok(new_ptr),
				Err(_) => cross_allocator_reallocation(
					|ptr, old_layout| unsafe { self.primary.deallocate(ptr, old_layout) },
					|zeroed| match zeroed {
						true => self.secondary.allocate_zeroed(new_layout),
						false => self.secondary.allocate(new_layout),
					},
					ptr,
					old_layout,
					new_layout,
					zeroed,
				),
			},
			false => match unsafe { self.secondary.reallocate(ptr, old_layout, new_layout) } {
				Ok(new_ptr) => Ok(new_ptr),
				Err(_) => cross_allocator_reallocation(
					|ptr, old_layout| unsafe { self.secondary.deallocate(ptr, old_layout) },
					|zeroed| match zeroed {
						true => self.primary.allocate_zeroed(new_layout),
						false => self.primary.allocate(new_layout),
					},
					ptr,
					old_layout,
					new_layout,
					zeroed,
				),
			},
		}
	}

	#[inline]
	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
		zeroed: bool,
	) -> Result<(), AllocError>
	where
		P: Owning,
	{
		match self.primary.owns(ptr, layout) {
			true => unsafe { self.primary.resize(ptr, layout, new_size) },
			false => unsafe { self.secondary.resize(ptr, layout, new_size) },
		}
	}
}

unsafe impl<P: Allocator + Owning, S: Allocator> Allocator for Fallback<P, S> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, true) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { self.deallocate(ptr, layout) }

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.reallocate(ptr, old_layout, new_layout, false)
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.reallocate(ptr, old_layout, new_layout, true)
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		self.resize(ptr, layout, new_size, false)
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		self.resize(ptr, layout, new_size, true)
	}
}

impl<P: Resettable, S: Resettable> Resettable for Fallback<P, S> {
	delegate_resettable!(primary, secondary);
}

impl<P: Owning, S: Owning> Owning for Fallback<P, S> {
	delegate_owning!(primary, secondary);
}

impl<P: Usage, S: Usage> Usage for Fallback<P, S> {
	delegate_usage!(primary, secondary);
}
