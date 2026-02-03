// region: DynAllocator

use saga_core::{alloc::Layout, num::NonZero, ops::Deref, ptr::NonNull};

use saga_core::{alloc::Allocator, slice};

use super::{AllocError, AllocResult};

pub struct DynAllocator(DynAllocatorImpl);

static_assertions::assert_impl_all!(DynAllocator: Send, Sync);

unsafe impl Send for DynAllocator {}
unsafe impl Sync for DynAllocator {}

impl DynAllocator {
	#[must_use]
	#[inline]
	pub const fn new(alloc: *const (), vtable: &'static DynAllocatorVTable) -> Self {
		Self(DynAllocatorImpl { alloc, vtable })
	}

	#[inline(always)]
	pub const fn from_allocator<A: super::Allocator + Send + Sync>(alloc: &A) -> Self { Self(dyn_allocator(alloc)) }
}

impl Deref for DynAllocator {
	type Target = DynAllocatorImpl;

	#[inline(always)]
	fn deref(&self) -> &Self::Target { &self.0 }
}

impl<A: super::Allocator + Send + Sync> From<&A> for DynAllocator {
	#[inline(always)]
	fn from(alloc: &A) -> Self { Self::from_allocator(alloc) }
}

pub struct SendableDynAllocator(DynAllocatorImpl);

static_assertions::assert_impl_all!(SendableDynAllocator: Send);
static_assertions::assert_not_impl_all!(SendableDynAllocator: Sync);

unsafe impl Send for SendableDynAllocator {}

impl SendableDynAllocator {
	#[inline]
	#[must_use]
	pub const fn new(alloc: *const (), vtable: &'static DynAllocatorVTable) -> Self {
		Self(DynAllocatorImpl { alloc, vtable })
	}

	#[inline]
	#[must_use]
	pub const fn from_allocator<A: super::Allocator + Send>(alloc: &A) -> Self { Self(dyn_allocator(alloc)) }
}

impl Deref for SendableDynAllocator {
	type Target = DynAllocatorImpl;

	#[inline(always)]
	fn deref(&self) -> &Self::Target { &self.0 }
}

impl<A: super::Allocator + Send> From<&A> for SendableDynAllocator {
	#[inline(always)]
	fn from(value: &A) -> Self { Self::from_allocator(value) }
}

pub struct LocalDynAllocator(DynAllocatorImpl);

static_assertions::assert_not_impl_all!(LocalDynAllocator: Send, Sync);

impl LocalDynAllocator {
	#[inline]
	#[must_use]
	pub const fn new(alloc: *const (), vtable: &'static DynAllocatorVTable) -> Self {
		Self(DynAllocatorImpl { alloc, vtable })
	}

	#[inline(always)]
	pub const fn from_allocator<A: super::Allocator>(alloc: &A) -> Self { Self(dyn_allocator(alloc)) }
}

impl Deref for LocalDynAllocator {
	type Target = DynAllocatorImpl;

	#[inline(always)]
	fn deref(&self) -> &Self::Target { &self.0 }
}

impl<A: super::Allocator> From<&A> for LocalDynAllocator {
	#[inline(always)]
	fn from(value: &A) -> Self { Self::from_allocator(value) }
}

#[derive(Debug, PartialEq, Hash)]
pub struct DynAllocatorImpl {
	alloc: *const (),
	vtable: &'static DynAllocatorVTable,
}

impl DynAllocatorImpl {
	pub const fn new(alloc: *const (), vtable: &'static DynAllocatorVTable) -> Self { Self { alloc, vtable } }
}

static_assertions::assert_not_impl_all!(DynAllocatorImpl: Send, Sync);

unsafe impl Allocator for DynAllocatorImpl {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (self.vtable.proc)(self.alloc, Proc::Allocate(layout)) }
	}

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (self.vtable.proc)(self.alloc, Proc::AllocateZeroed(layout)) }
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let _ = unsafe { (self.vtable.proc)(self.alloc, Proc::Deallocate(ptr, layout)) };
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe {
			(self.vtable.proc)(self.alloc, Proc::Resize(ptr, layout, new_size))?;
		}
		Ok(())
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe {
			(self.vtable.proc)(self.alloc, Proc::ResizeZeroed(ptr, layout, new_size))?;
		}
		Ok(())
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (self.vtable.proc)(self.alloc, Proc::Reallocate(ptr, old_layout, new_layout)) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { (self.vtable.proc)(self.alloc, Proc::ReallocateZeroed(ptr, old_layout, new_layout)) }
	}
}

#[inline(always)]
const fn dyn_allocator<A: super::Allocator>(alloc: &A) -> DynAllocatorImpl {
	DynAllocatorImpl::new(
		core::ptr::from_ref(alloc).cast::<()>(),
		const { &DynAllocatorVTable::new(allocator_proc::<A>) },
	)
}

// region: VTable

#[allow(unpredictable_function_pointer_comparisons)]
#[derive(Debug, Clone, Copy, PartialEq, Hash)]
pub struct DynAllocatorVTable {
	proc: unsafe fn(*const (), Proc) -> AllocResult,
	// allocate: unsafe fn(*const (), Layout) -> AllocResult,
	// allocate_zeroed: unsafe fn(*const (), Layout) -> AllocResult,
	// deallocate: unsafe fn(*const (), NonNull<u8>, Layout),
	// resize: unsafe fn(*const (), NonNull<u8>, Layout, Layout) -> Result<(), AllocError>,
	// resize_zeroed: unsafe fn(*const (), NonNull<u8>, Layout, Layout) -> Result<(), AllocError>,
	// realloc: unsafe fn(*const (), NonNull<u8>, Layout, Layout) -> AllocResult,
	// realloc_zeroed: unsafe fn(*const (), NonNull<u8>, Layout, Layout) -> AllocResult,

	// clone: unsafe fn(*const ()) -> (*const (), Self),
	// drop: unsafe fn(*const ()),
}

static_assertions::assert_impl_all!(DynAllocatorVTable: Send, Sync);

impl DynAllocatorVTable {
	#[inline(always)]
	pub const fn new(proc: unsafe fn(*const (), Proc) -> AllocResult) -> Self { DynAllocatorVTable { proc } }
}

#[derive(Debug, Clone, Copy, Hash)]
pub enum Proc {
	Allocate(Layout),
	AllocateZeroed(Layout),
	Resize(NonNull<u8>, Layout, NonZero<usize>),
	ResizeZeroed(NonNull<u8>, Layout, NonZero<usize>),
	Reallocate(NonNull<u8>, Layout, Layout),
	ReallocateZeroed(NonNull<u8>, Layout, Layout),
	Deallocate(NonNull<u8>, Layout),
}

/// # Safety
///
/// - `alloc` can't be null.
/// - `alloc` must be a valid pointer to an allocator of type `A`.
#[inline(always)]
unsafe fn allocator_proc<A: super::Allocator>(alloc: *const (), proc: Proc) -> Result<NonNull<[u8]>, AllocError> {
	let alloc = unsafe { alloc.cast::<A>().as_ref().unwrap_unchecked() };

	match proc {
		Proc::Allocate(layout) => A::allocate(alloc, layout),
		Proc::AllocateZeroed(layout) => A::allocate_zeroed(alloc, layout),
		Proc::Deallocate(ptr, layout) => {
			unsafe { A::deallocate(alloc, ptr, layout) };
			Ok(NonNull::from(slice::empty()))
		},
		Proc::Reallocate(ptr, old_layout, new_layout) => unsafe { A::reallocate(alloc, ptr, old_layout, new_layout) },
		Proc::ReallocateZeroed(ptr, old_layout, new_layout) => unsafe {
			A::reallocate_zeroed(alloc, ptr, old_layout, new_layout)
		},
		Proc::Resize(ptr, old_layout, new_layout) => unsafe {
			A::resize(alloc, ptr, old_layout, new_layout)?;
			Ok(NonNull::from(slice::empty()))
		},
		Proc::ResizeZeroed(ptr, old_layout, new_layout) => unsafe {
			A::resize_zeroed(alloc, ptr, old_layout, new_layout)?;
			Ok(NonNull::from(slice::empty()))
		},
	}
}

// endregion: VTable

// endregion: RawAllocator
