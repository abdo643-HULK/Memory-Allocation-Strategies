pub mod arena;
pub mod bitmapped_block;
pub mod buddy;
pub mod fixed;
// pub mod free_list;
pub mod pool;
pub mod ring_buffer;
pub mod stack;
pub mod tagged_frame;

pub use self::{
	arena::{Arena, ArenaDescriptor},
	buddy::BitmappedBuddyAllocator,
	fixed::{
		BorrowedBufferAllocator,
		FixedAllocator,
		FixedSizeAllocator,
		Policy as FixedPolicy,
		SharedBorrowedBufferAllocator,
		SharedFixedBufferAllocator,
		policies as fixed_policies,
	},
	ring_buffer::{
		LocalAllocator as LocalRingBufferAllocator,
		LocalImpl,
		LockFreeAllocator as LockFreeRingBufferAllocator,
		LockFreeImpl,
		RingAllocator,
		RingBufferAllocator,
	},
	stack::{
		DoubleEndedStack as DoubleEndedStackAllocator,
		SmallStack as SmallStackAllocator,
		Stack as StackAllocator,
	},
	tagged_frame::*,
};

pub type LinearAllocator<A = crate::Global, GS = crate::allocator::policies::ExponentialGrowth> = Arena<A, GS>;
pub type BumpAllocator<A = crate::Global, GS = crate::allocator::policies::ExponentialGrowth> = Arena<A, GS>;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GrowthStrategy {
	/// The arena will never grow after the initial allocation.
	None,
	/// The arena will grow linearly, meaning that it will allocate a new bucket of the same size as the previous one.
	Linear,
	/// The arena will grow exponentially, meaning that it will allocate a new bucket that is twice the size of the previous one.
	#[default]
	Exponential,
}

impl GrowthStrategy {
	#[inline(always)]
	pub const fn next_size(self, current_size: usize) -> Option<core::num::NonZeroUsize> {
		match self {
			Self::None => None,
			Self::Linear => core::num::NonZeroUsize::new(current_size),
			Self::Exponential => core::num::NonZeroUsize::new(current_size * 2),
		}
	}
}
