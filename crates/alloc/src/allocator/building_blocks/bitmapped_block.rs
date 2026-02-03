use saga_core::{alloc::Layout, fmt::Debug, ptr::NonNull};

use saga_core::{
	alloc::{AllocError, Allocator},
	cmp::usize,
};

use crate::allocator::policies::{self, ThreadingPolicy};

pub struct Const<const BLOCK_SIZE: usize> {}

pub struct Runtime {
	// pub array: crate::collections::Vec<T, A>,
	pub block_layout: Layout,
}

pub struct LocalInner {}
pub struct SharedInner {}

pub type Local = policies::threading::Local<LocalInner>;
pub type Shared = policies::threading::ThreadSafe<SharedInner>;

#[derive(Debug)]
pub struct BitmappedBlock<A: Allocator, P, const MIN_ALIGNMENT: usize = 1, const MULTIBLOCK: bool = true> {
	block_layout: Layout,
	parent: A,
	block_policy: P,

	blocks: usize,
	payload: NonNull<u8>,
	start_idx: usize,
	// For multiblock, '_control' is a BitVector, otherwise just a regular ulong[]
	// static if (multiBlock)
	// {
	// Keeps track of first block which has never been used in an allocation.
	// All blocks which are located right to the '_freshBit', should have never been
	// allocated
	//     private ulong _freshBit;
	//     private BitVector _control;
	// }
	// else
	// {
	//     private ulong[] _control;
	// }
}

impl<A: Allocator, P, const MIN_ALIGNMENT: usize, const MULTIBLOCK: bool>
	BitmappedBlock<A, P, MIN_ALIGNMENT, MULTIBLOCK>
{
	pub const MULTIBLOCK: bool = MULTIBLOCK; // Placeholder, should be set based on P or other conditions

	pub fn with_capacity(block_layout: Layout, capacity: usize) -> Result<Self, AllocError>
	where
		A: Default,
	{
		Self::with_capacity_in(block_layout, capacity, A::default())
	}

	pub fn with_capacity_in(block_layout: Layout, capacity: usize, parent: A) -> Result<Self, AllocError> {
		let to_allocate = total_allocation(capacity, block_layout.size(), MIN_ALIGNMENT);
		let Ok(layout) = Layout::from_size_align(to_allocate, block_layout.align().max(MIN_ALIGNMENT)) else {
			return Err(AllocError);
		};

		let data = parent.allocate(layout).ok().ok_or(AllocError)?;
		assert!(data.cast::<usize>().is_aligned(), "Data must be aligned properly");

		let total_bits = data.len() * 8;
		let bits_per_block = block_layout.size() * 8 + 1;
		let blocks = total_bits / bits_per_block;

		// Reality is a bit more complicated, iterate until a good number of
		// blocks found.
		let mut iter = (0..=blocks).rev();
		let (local_blocks, payload) = loop {
			// let start = blocks.next_multiple_of(layout.align());
			let Some(local_blocks) = iter.next() else {
				break (0, NonNull::dangling());
			};

			let control_words = local_blocks.div_ceil(64);
			let payload = NonNull::slice_from_raw_parts(
				unsafe { data.cast::<u8>().byte_add(control_words * 8) },
				data.len() - control_words * 8,
			);

			if payload.len() < local_blocks * block_layout.size() {
				// Overestimated
				continue;
			}

			match Self::MULTIBLOCK {
				true => {
					// self.control =
				},
				false => todo!(),
			}

			break (local_blocks, payload.cast::<u8>());
		};

		for local_blocks in (0..blocks).rev() {}

		// size_t localBlocks;
		// for (localBlocks = blocks; localBlocks; --localBlocks)
		// {
		//     immutable controlWords = localBlocks.divideRoundUp(64);
		//     auto payload = data[controlWords * 8 .. $].roundStartToMultipleOf(
		//         alignment);
		//     if (payload.length < localBlocks * blockSize)
		//     {
		//         // Overestimated
		//         continue;
		//     }

		//     // Need the casts for shared versions
		//     static if (multiBlock)
		//     {
		//         _control = cast(typeof(_control)) BitVector((cast(ulong*) data.ptr)[0 .. controlWords]);
		//         (cast(BitVector) _control)[] = 0;
		//     }
		//     else
		//     {
		//         _control = (cast(typeof(_control.ptr)) data.ptr)[0 .. controlWords];
		//         _control[] = 0;
		//     }

		//     _payload = cast(typeof(_payload)) payload;
		//     break;
		// }

		// _blocks = cast(typeof(_blocks)) localBlocks;

		// assert!(blocks * blockSize >= capacity);

		Ok(Self {
			block_layout,
			parent,
			block_policy: todo!(),
			blocks: todo!(),
			payload,
			start_idx: todo!(),
		})
	}
}

impl<A: Allocator, P, const MIN_ALIGNMENT: usize> BitmappedBlock<A, P, MIN_ALIGNMENT> {
	pub fn block_layout(&self) -> Layout {
		self.block_layout
	}
}

unsafe impl<A: Allocator, P, const MIN_ALIGNMENT: usize> Allocator for BitmappedBlock<A, P, MIN_ALIGNMENT> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, saga_core::alloc::AllocError> {
		todo!()
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		match Self::MULTIBLOCK {
			true => todo!(),
			false => todo!(),
		}

		// self.parent.deallocate(ptr, layout);

		//         static if (multiBlock)
		// {
		//     void* start = cast(void*) _control.rep.ptr;
		// }
		// else
		// {
		//     void* start = cast(void*) _control.ptr;
		// }
		// void* end = cast(void*) (_payload.ptr + _payload.length);
		// parent.deallocate(start[0 .. end - start]);
		todo!()
	}
}

impl<A: Allocator, P, const MIN_ALIGNMENT: usize, const MULTIBLOCK: bool> Drop
	for BitmappedBlock<A, P, MIN_ALIGNMENT, MULTIBLOCK>
{
	fn drop(&mut self) {
		match Self::MULTIBLOCK {
			true => todo!(),
			false => todo!(),
		}

		NonNull::as_ptr(self)

		// self.parent.deallocate(blocks, self.block_layout);
	}
}

fn total_allocation(capacity: usize, block_size: usize, min_alignment: usize) -> usize {
	let blocks = capacity.div_ceil(block_size);
	let leading_usize = blocks.div_ceil(usize::BITS as usize);
	let initial_alignment = usize::min(1, 1 << usize::min(31, (leading_usize * 8).trailing_zeros() as usize));

	let max_slack = match min_alignment <= initial_alignment {
		true => 0,
		false => min_alignment - initial_alignment,
	};

	leading_usize * 8 + max_slack + block_size * blocks
}

// private size_t totalAllocation(size_t capacity)
// {
//     auto blocks = capacity.divideRoundUp(blockSize);
//     auto leadingUlongs = blocks.divideRoundUp(64);
//     import std.algorithm.comparison : min;
//     immutable initialAlignment = min(parentAlignment,
//         1U << min(31U, trailingZeros(leadingUlongs * 8)));
//     auto maxSlack = alignment <= initialAlignment
//         ? 0
//         : alignment - initialAlignment;
//     return leadingUlongs * 8 + maxSlack + blockSize * blocks;
// }

// struct BitmappedBlock(size_t theBlockSize, uint theAlignment = platformAlignment,
//    ParentAllocator = NullAllocator, Flag!"multiblock" f = Yes.multiblock)
