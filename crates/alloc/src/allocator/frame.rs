use saga_core::{alloc::Layout, ptr::NonNull};

use saga_core::alloc::AllocError;

use super::Allocator;
use crate::{Global, allocator::error, boxed::Box, collections::Vec};

pub type FrameCount = u32;

pub type SingleFrameAllocator<A> = FrameAllocator<1, A>;
pub type DoubleFrameAllocator<A> = FrameAllocator<2, A>;
pub type TripleFrameAllocator<A> = FrameAllocator<3, A>;

pub struct FrameAllocator<const MAX_FRAMES: usize, A: Allocator = Global> {
	ptr: NonNull<[u8]>,
	offset: usize,
	index: u32,
	count: FrameCount,
	alloc: A,
}

impl<const MAX_FRAMES: usize, A: Allocator + Unpin> FrameAllocator<MAX_FRAMES, A> {
	pub fn new(allocator: A, frame_count: FrameCount) -> Result<Self, AllocError> {
		Ok(Self {
			ptr: allocator.allocate(
				Layout::array::<u8>(frame_count as usize)
					.ok()
					.ok_or_else(|| error::invalid_layout(error::Overflow))?,
			)?,
			index: 0,
			offset: 0,
			count: frame_count,
			alloc: allocator,
		})
	}
}

impl<const MAX_FRAMES: usize, A: Allocator> Drop for FrameAllocator<MAX_FRAMES, A> {
	fn drop(&mut self) {
		unsafe {
			self.alloc
				.deallocate(self.ptr.cast(), Layout::array::<u8>(self.ptr.len()).unwrap())
		}
	}
}

impl<const MAX_FRAMES: usize, A: Allocator + Unpin> FrameAllocator<MAX_FRAMES, A> {
	pub fn virtual_index(&self) -> usize { self.index as usize * MAX_FRAMES + self.offset }

	pub fn reset(&mut self) { self.index += self.index % self.count; }

	pub fn advance(&mut self) -> Result<(), ()> {
		if self.index >= self.count {
			return Err(());
		}

		self.offset += 1;
		if self.offset >= MAX_FRAMES {
			self.offset = 0;
			self.index += 1;
		}

		Ok(())
	}
}
