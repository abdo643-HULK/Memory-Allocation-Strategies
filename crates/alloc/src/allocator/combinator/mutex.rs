#![cfg(any(feature = "std", test))]

use saga_core::{
	alloc::Layout,
	num::NonZero,
	ops::{Deref, DerefMut},
	ptr::NonNull,
};
use std::sync::{Mutex, PoisonError};

use saga_core::log::trace;

use crate::{AllocError, AllocResult, Allocator, Owning, Resettable, Usage};

#[derive(Debug, Default)]
pub struct MutexAllocator<A>(Mutex<A>);

impl<A> MutexAllocator<A> {
	#[inline]
	pub const fn new(parent: A) -> Self { Self(Mutex::new(parent)) }

	#[inline]
	pub fn into_inner(self) -> Result<A, PoisonError<A>> { Mutex::into_inner(self.0) }
}

impl<A: Allocator> Deref for MutexAllocator<A> {
	type Target = Mutex<A>;

	fn deref(&self) -> &Self::Target { &self.0 }
}

impl<A: Allocator> DerefMut for MutexAllocator<A> {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}

unsafe impl<A: Allocator> Allocator for MutexAllocator<A> {
	#[inline]
	fn allocate(&self, layout: Layout) -> AllocResult { self.0.lock().unwrap().allocate(layout) }

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> AllocResult { self.0.lock().unwrap().allocate_zeroed(layout) }

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		unsafe { self.0.lock().unwrap().deallocate(ptr, layout) }
	}

	#[inline]
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.0.lock().unwrap().reallocate(ptr, old_layout, new_layout) }
	}

	#[inline]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.0.lock().unwrap().reallocate_zeroed(ptr, old_layout, new_layout) }
	}

	#[inline]
	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.0.lock().unwrap().resize(ptr, layout, new_size) }
	}

	#[inline]
	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.0.lock().unwrap().resize_zeroed(ptr, layout, new_size) }
	}
}

impl<A: Resettable> Resettable for MutexAllocator<A> {
	fn reset(&mut self, hint: crate::allocator::ResetHint) -> Result<(), crate::allocator::Unsupported> {
		trace!(target: "MutexAllocator::reset", "called with hint: {:?}", hint);
		let result = self.0.get_mut().unwrap();
		trace!(target: "MutexAllocator::reset", "locked mutex successfully");
		result.reset(hint)
	}

	unsafe fn reset_unchecked(&self, hint: crate::allocator::ResetHint) -> Result<(), crate::allocator::Unsupported> {
		self.0.lock().unwrap().reset_unchecked(hint)
	}
}

impl<A: Owning> Owning for MutexAllocator<A> {
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool { self.0.lock().unwrap().owns(ptr, layout) }
}

impl<A: Usage> Usage for MutexAllocator<A> {
	fn capacity(&self) -> usize { self.0.lock().unwrap().capacity() }

	fn used(&self) -> usize { self.0.lock().unwrap().used() }

	fn remaining(&self) -> usize { self.0.lock().unwrap().remaining() }
}

impl<A: Clone> Clone for MutexAllocator<A> {
	fn clone(&self) -> Self { Self::new(self.0.lock().unwrap().clone()) }
}

impl<A> AsRef<Mutex<A>> for MutexAllocator<A> {
	fn as_ref(&self) -> &Mutex<A> { &self.0 }
}

impl<A> From<A> for MutexAllocator<A> {
	fn from(alloc: A) -> Self { Self::new(alloc) }
}
