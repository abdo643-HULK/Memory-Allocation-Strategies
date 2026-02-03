use saga_core::{alloc::Layout, cell::Cell, ptr::NonNull};

use saga_core::{CachePadded, alloc::AllocError};
use saga_sync::atomic::{AtomicUsize, Ordering};

use crate::{
	Allocator,
	allocator::{Global, policies::threading as threading_policies},
};

pub type RingAllocator<P, A> = RingBufferAllocator<P, A>;

pub type LockFreeAllocator<A = Global, const ZEROED: bool = false> =
	RingBufferAllocator<threading_policies::ThreadSafe<LockFreeImpl>, A, ZEROED>;

pub type LocalAllocator<A = Global, const ZEROED: bool = false> =
	RingBufferAllocator<threading_policies::Local<LocalImpl>, A, ZEROED>;

// https://github.com/hexops/dawn/blob/main/src/dawn/native/RingBufferAllocator.h
// https://github.com/hexops/dawn/blob/main/src/dawn/native/RingBufferAllocator.cpp
#[derive(Debug)]
pub struct RingBufferAllocator<P, A: Allocator = Global, const ZEROED: bool = false> {
	ptr: NonNull<u8>,
	size: usize,

	threading_policy: P,
	alloc: A,
}

impl<const ZEROED: bool> LockFreeAllocator<Global, ZEROED> {
	pub fn new(size: usize) -> Result<Self, AllocError> { Self::new_in(size, Global) }
}

impl<P, A: Allocator, const ZEROED: bool> RingBufferAllocator<P, A, ZEROED> {
	pub fn lockfree(size: usize) -> Result<LockFreeAllocator<A, ZEROED>, AllocError>
	where
		A: Default,
	{
		LockFreeAllocator::new_in(size, A::default())
	}

	pub fn lockfree_in(size: usize, alloc: A) -> Result<LockFreeAllocator<A, ZEROED>, AllocError> {
		LockFreeAllocator::new_in(size, alloc)
	}
}

impl<P, A: Allocator, const ZEROED: bool> Drop for RingBufferAllocator<P, A, ZEROED> {
	fn drop(&mut self) {
		// SAFETY: We are the only owner of the memory, so we can safely deallocate it.
		unsafe {
			self.alloc
				.deallocate(self.ptr, Layout::from_size_align_unchecked(self.size, align_of::<u8>()))
		}
	}
}

impl<A: Allocator, const ZEROED: bool> LockFreeAllocator<A, ZEROED> {
	pub fn new_in(size: usize, alloc: A) -> Result<Self, AllocError> {
		let layout = unsafe { Layout::from_size_align_unchecked(size, align_of::<u8>()) };
		let ptr = match ZEROED {
			true => alloc.allocate_zeroed(layout),
			false => alloc.allocate(layout),
		}?;

		Ok(Self {
			ptr: ptr.cast(),
			size: ptr.len(),
			threading_policy: threading_policies::ThreadSafe::new(LockFreeImpl {
				offset: CachePadded::new(AtomicUsize::new(0)),
			}),
			alloc,
		})
	}

	pub fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let offset = self.threading_policy.allocate(self.size, layout);
		let ptr = unsafe { self.ptr.add(offset) };
		Ok(NonNull::slice_from_raw_parts(ptr, layout.size()))
	}
}

impl<A: Allocator, const ZEROED: bool> LocalAllocator<A, ZEROED> {
	pub fn new_in(size: usize, alloc: A) -> Result<Self, AllocError> {
		let ptr = unsafe { alloc.allocate(Layout::from_size_align_unchecked(size, align_of::<u8>()))? };

		Ok(Self {
			ptr: ptr.cast(),
			size: ptr.len(),
			threading_policy: threading_policies::Local::new(LocalImpl { offset: Cell::new(0) }),
			alloc,
		})
	}

	pub fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let offset = self.threading_policy.allocate(self.size, layout);
		let ptr = unsafe { self.ptr.add(offset) };
		Ok(NonNull::slice_from_raw_parts(ptr, layout.size()))
	}
}

unsafe impl<A: Allocator, const ZEROED: bool> Allocator for LockFreeAllocator<A, ZEROED> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { Self::allocate(self, layout) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		match self.allocate(layout) {
			Ok(ptr) => {
				(!ZEROED).then(|| unsafe { ptr.cast::<u8>().write_bytes(0, ptr.len()) });
				Ok(ptr)
			},
			Err(e) => Err(e),
		}
	}

	unsafe fn deallocate(&self, _ptr: NonNull<u8>, _layout: Layout) {}
}

unsafe impl<A: Allocator, const ZEROED: bool> Allocator for LocalAllocator<A, ZEROED> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { Self::allocate(self, layout) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		match self.allocate(layout) {
			Ok(ptr) => {
				(!ZEROED).then(|| unsafe { ptr.cast::<u8>().write_bytes(0, ptr.len()) });
				Ok(ptr)
			},
			Err(e) => Err(e),
		}
	}

	unsafe fn deallocate(&self, _ptr: NonNull<u8>, _layout: Layout) {}
}

pub struct LockFreeImpl {
	offset: CachePadded<AtomicUsize>,
}

impl LockFreeImpl {
	pub fn allocate(&self, ring_size: usize, layout: Layout) -> usize {
		let size = layout.pad_to_align().size();
		// NOTE:
		// Relaxed should be enough here, since the size is local to each thread and we don't care about the order of allocations.
		// (No need for acquire/release semantics)
		let prev_offset = self.offset.fetch_add(size, Ordering::Relaxed);
		assert!(prev_offset + size <= ring_size, "Out of memory");
		prev_offset
	}
}

pub struct LocalImpl {
	offset: Cell<usize>,
}

impl LocalImpl {
	pub fn allocate(&self, ring_size: usize, layout: Layout) -> usize {
		let size = layout.pad_to_align().size();
		let prev_offset = self.offset.get();
		assert!(prev_offset + size <= ring_size, "Out of memory");
		self.offset.set(prev_offset + size);
		prev_offset
	}
}
