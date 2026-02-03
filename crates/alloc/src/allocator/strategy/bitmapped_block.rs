use saga_core::{
	alloc::{Layout, LayoutError},
	cell::{Cell, Ref, RefCell, RefMut},
	fmt::{self, Debug},
	marker::PhantomData,
	mem::ManuallyDrop,
	num::NonZero,
	ops::{Bound, Deref, DerefMut, Range, RangeBounds},
	ptr::{self, NonNull},
};

use saga_core::log::{debug, info, trace};
use saga_core::{
	alloc::{AllocError, Allocator, LayoutExt, layout_repeat},
	cmp::usize,
	mem::Alignment,
	ptr::Unique,
	try_err,
};
use saga_sync::{
	SpinMutex,
	SpinMutexGuard,
	atomic::{Ordering, Primitive},
};

use crate::{
	EmptyAllocator,
	Global,
	SizedTypeProperties,
	Vec,
	allocator::{
		bitmapped_block,
		error,
		policies::{self, ThreadingPolicy},
	},
	util::ScopeGuard,
};

pub use self::free_list::{BitVecFreeList, BitVecFreeListUnmanaged, SLOT_FREE, SLOT_USED};

pub(crate) use self::bit_storage::{BitStorage, Index as BitStorageIndex, RawBitStorage};

pub trait BlockLayoutPolicy {
	fn block_layout(&self) -> Layout;
}

pub struct Const<const SIZE: usize, const ALIGN: usize = 1> {
	_priv: (),
}

impl<const SIZE: usize, const ALIGN: usize> Const<SIZE, ALIGN> {
	pub const fn new() -> Self {
		const { Alignment::new(ALIGN).expect("Invalid alignment for BitmappedBlock") };
		Self { _priv: () }
	}

	pub const fn block_layout(&self) -> Layout {
		// Safety: BLOCK_SIZE and BLOCK_ALIGNMENT are constants, so they are guaranteed to be valid. We made sure BLOCK_ALIGNMENT is a valid alignment in constructor.
		unsafe { Layout::from_size_align_unchecked(SIZE, ALIGN) }
	}
}

impl<const SIZE: usize, const ALIGN: usize> Default for Const<SIZE, ALIGN> {
	fn default() -> Self { Self::new() }
}

impl<const SIZE: usize, const ALIGN: usize> BlockLayoutPolicy for Const<SIZE, ALIGN> {
	fn block_layout(&self) -> Layout { self.block_layout() }
}

pub struct Runtime {
	pub block_layout: Layout,
}

impl Runtime {
	pub const fn new(block_layout: Layout) -> Self { Self { block_layout } }

	pub const fn block_layout(&self) -> Layout { self.block_layout }
}

impl BlockLayoutPolicy for Runtime {
	fn block_layout(&self) -> Layout { self.block_layout }
}

pub type Local = policies::threading::Local<RefCell<State>>;
pub type Shared = policies::threading::ThreadSafe<SpinMutex<State>>;

#[derive(Debug)]
pub struct State {
	free_list: BitVecFreeListUnmanaged,
	start_storage_idx: usize,
	// Keeps track of first block which has never been used in an allocation.
	// All blocks which are located right to the 'unused_storage_idx', should have never been allocated
	unused_storage_idx: usize,
}

impl State {
	pub const fn new() -> Self {
		Self {
			free_list: BitVecFreeListUnmanaged::new(),
			start_storage_idx: 0,
			unused_storage_idx: 0,
		}
	}
}

impl Default for State {
	fn default() -> Self { Self::new() }
}

pub trait Policies {
	type Block: BlockLayoutPolicy;
	type Threading: ThreadingPolicy<Target = State>;

	// const MULTIBLOCK: bool = true;
}

pub struct PolicyDescriptor<P: Policies> {
	pub block_policy: P::Block,
	pub threading_policy: P::Threading,
}

pub type BitmappedBlockDefaultPolicies = BitmappedBlockPolicies<Runtime, Local>;

#[derive(Debug, Clone, Copy)]
pub struct BitmappedBlockPolicies<B = Runtime, T = Local> {
	pub block_policy: B,
	pub threading_policy: T,
}

impl<B: BlockLayoutPolicy, T: ThreadingPolicy<Target = State>> Policies for BitmappedBlockPolicies<B, T> {
	type Block = B;
	type Threading = T;

	// const MULTIBLOCK: bool = MULTIBLOCK;
}

trait ThreadingPolicyImpl {
	type Ref<'a>: Deref<Target = BitVecFreeListUnmanaged>
	where
		Self: 'a;
	type RefMut<'a>: DerefMut<Target = BitVecFreeListUnmanaged>
	where
		Self: 'a;

	fn free_list(&self) -> Self::Ref<'_>;
	fn free_list_mut(&self) -> Self::RefMut<'_>;
}

pub struct LocalState {
	free_list: RefCell<BitVecFreeListUnmanaged>,
	start_storage_idx: Cell<usize>,
	// Keeps track of first block which has never been used in an allocation.
	// All blocks which are located right to the 'unused_storage_idx', should have never been allocated
	unused_storage_idx: Cell<usize>,
}

impl ThreadingPolicyImpl for LocalState {
	type Ref<'a> = Ref<'a, BitVecFreeListUnmanaged>;
	type RefMut<'a> = RefMut<'a, BitVecFreeListUnmanaged>;

	fn free_list<'a>(&'a self) -> Self::Ref<'a> { self.free_list.borrow() }
	fn free_list_mut<'a>(&'a self) -> Self::RefMut<'a> { self.free_list.borrow_mut() }
}

pub struct SharedState {
	free_list: SpinMutex<BitVecFreeListUnmanaged>,
	start_storage_idx: usize,
	// Keeps track of first block which has never been used in an allocation.
	// All blocks which are located right to the 'unused_storage_idx', should have never been allocated
	unused_storage_idx: usize,
}

impl ThreadingPolicyImpl for SharedState {
	type Ref<'a> = SpinMutexGuard<'a, BitVecFreeListUnmanaged>;
	type RefMut<'a> = SpinMutexGuard<'a, BitVecFreeListUnmanaged>;

	fn free_list(&self) -> Self::Ref<'_> { self.free_list.lock() }
	fn free_list_mut(&self) -> Self::RefMut<'_> { self.free_list.lock() }
}

pub const fn calculate_min_allocation_size(block_layout: Layout, blocks: usize) -> Result<Layout, LayoutError> {
	const { assert!(BitStorage::CAPACITY == 64, "Update assert message below") };
	// assert!(
	// 	blocks.is_multiple_of(BitStorage::BITS as usize),
	// 	"blocks_count must be a multiple of 64",
	// );

	match BitmappedBlockLayout::new(block_layout, blocks) {
		Ok(BitmappedBlockLayout { layout, .. }) => Ok(layout),
		Err(e) => Err(e),
	}
}

// struct BitmappedBlock(
// 	size_t theBlockSize,
// 	uint theAlignment = platformAlignment,
// 	ParentAllocator = NullAllocator,
// 	Flag!"multiblock" f = Yes.multiblock
// )

#[derive(Debug)]
pub struct BitmappedBlock<
	P: Policies = BitmappedBlockDefaultPolicies,
	A: Allocator = Global,
	const MULTIBLOCK: bool = true,
> {
	parent: A,
	block_policy: P::Block,
	state: P::Threading,

	blocks: Blocks,

	free_list: RefCell<BitVecFreeListUnmanaged>,
	// free_list: RefCell<BitSetFreeList<BitSetFreeListVariable, crate::EmptyAllocator>>,
	// Keeps track of first block which has never been used in an allocation.
	// All blocks which are located right to the '_freshBit', should have never been
	// fresh_bit: Cell<usize>,
	start_storage_idx: Cell<usize>,
}

impl<P: Policies, A: Allocator, const MULTIBLOCK: bool> BitmappedBlock<P, A, MULTIBLOCK> {
	pub const SHARED: bool = false; // Placeholder, should be set based on P or other conditions
	// pub const MULTIBLOCK: bool = P::MULTIBLOCK;
	pub const MULTIBLOCK: bool = MULTIBLOCK;

	const _ASSERTS: () = {
		assert!(
			MULTIBLOCK == Self::MULTIBLOCK,
			"MULTIBLOCK const generic must match Policies::MULTIBLOCK"
		);
	};

	#[inline]
	pub fn local(
		capacity: usize,
		block_policy: P::Block,
		parent: A,
	) -> Result<BitmappedBlock<BitmappedBlockPolicies<P::Block, Local>, A, MULTIBLOCK>, AllocError> {
		BitmappedBlock::new_in(
			capacity,
			PolicyDescriptor {
				block_policy,
				threading_policy: policies::threading::Local::new(RefCell::new(State::new())),
			},
			parent,
		)
	}

	#[inline]
	pub fn shared(
		capacity: usize,
		block_policy: P::Block,
		parent: A,
	) -> Result<BitmappedBlock<BitmappedBlockPolicies<P::Block, Shared>, A, MULTIBLOCK>, AllocError> {
		BitmappedBlock::new_in(
			capacity,
			PolicyDescriptor {
				block_policy,
				threading_policy: policies::threading::ThreadSafe::new(SpinMutex::new(State::new())),
			},
			parent,
		)
	}

	#[inline]
	pub fn new_in(capacity: usize, desc: PolicyDescriptor<P>, parent: A) -> Result<Self, AllocError> {
		let block_layout = desc.block_policy.block_layout();

		let BitmappedBlockLayout { layout, .. } = BitmappedBlockLayout::new(block_layout, capacity)
			.ok()
			.ok_or_else(|| error::invalid_layout(error::Overflow))?;

		Self::new_priv(parent.allocate(layout)?, desc, block_layout, capacity, parent)
			.ok()
			.ok_or_else(|| error::invalid_layout(error::Overflow))
	}
}

impl<P: Policies, A: Allocator, const MULTIBLOCK: bool> BitmappedBlock<P, A, MULTIBLOCK> {
	fn new_priv(
		buffer: NonNull<[u8]>,
		desc: PolicyDescriptor<P>,
		block_layout: Layout,
		blocks: usize,
		parent: A,
	) -> Result<Self, LayoutError> {
		// assert!(
		// 	blocks.is_multiple_of(BitStorage::BITS as usize),
		// 	"blocks_count must be a multiple of {}",
		// 	BitStorage::BITS
		// );
		assert!(
			buffer.cast::<RawBitStorage>().is_aligned(),
			"Buffer must be aligned properly"
		);

		let layout = BitmappedBlockLayout::new(block_layout, blocks)?;

		Ok(Self {
			parent,
			block_policy: desc.block_policy,

			blocks: Blocks {
				block_layout,
				ptr: unsafe { buffer.cast::<u8>().byte_add(layout.blocks_offset) },
				len: blocks,
			},
			state: desc.threading_policy,

			free_list: RefCell::new(BitVecFreeListUnmanaged::from_buffer(NonNull::slice_from_raw_parts(
				unsafe { buffer.cast::<BitStorage>().byte_add(layout.free_list_buffer_offset) },
				blocks.div_ceil(BitStorage::CAPACITY as usize),
			))),

			start_storage_idx: Cell::new(0),
		})
	}
}

impl<P: Policies, A: Allocator, const MULTIBLOCK: bool> Drop for BitmappedBlock<P, A, MULTIBLOCK> {
	#[inline]
	fn drop(&mut self) {
		let ptr = self.free_list.get_mut().ptr.as_non_null_ptr().cast::<u8>();

		unsafe { self.free_list.get_mut().drop_in_place(EmptyAllocator) };

		let BitmappedBlockLayout { layout, .. } =
			BitmappedBlockLayout::new(self.block_layout(), self.len()).expect("Failed to create BitmappedBlockLayout");

		unsafe { self.parent.deallocate(ptr, layout) };
	}
}

impl<P: Policies, A: Allocator, const MULTIBLOCK: bool> BitmappedBlock<P, A, MULTIBLOCK> {
	#[inline]
	#[allow(clippy::len_without_is_empty)]
	pub const fn len(&self) -> usize { self.blocks.len }

	#[inline]
	pub const fn block_policy(&self) -> &P::Block { &self.block_policy }
}

impl<P: Policies, A: Allocator, const MULTIBLOCK: bool> BitmappedBlock<P, A, MULTIBLOCK> {
	#[inline]
	pub fn block_layout(&self) -> Layout { self.block_policy.block_layout() }

	#[inline]
	pub fn byte_size(&self) -> usize { self.blocks.len * self.block_layout().size() }

	// unsafe fn free_list(raw: BitVecFreeListRawParts) -> BitVecFreeList<EmptyAllocator> {
	// 	unsafe { BitVecFreeList::from_raw_parts(raw, EmptyAllocator) }
	// }

	// unsafe fn free_list(&self) -> ManuallyDrop<BitVecFreeList<EmptyAllocator>> {
	// 	ManuallyDrop::new(unsafe { BitVecFreeList::from_raw_parts(self.free_list.get(), EmptyAllocator) })
	// }
}

impl<P: Policies, A: Allocator> BitmappedBlock<P, A, true> {
	/// Adjusts the memoized `start_idx` to the leftmost control word that has at
	/// least one zero bit. Assumes all control words to the left of
	/// `free_list[start_idx]` are already occupied.
	fn adjust_start_idx(&self) {
		let free_list = self.free_list.borrow();

		let start_idx = self.start_storage_idx.get();
		let count = free_list
			.iter()
			.skip(start_idx)
			.take_while(|b| b.all(free_list::SLOT_USED))
			.count();

		self.start_storage_idx.set(self.start_storage_idx.get() + count);
	}

	/// Returns the blocks corresponding to the range retrieved from the free list.
	fn blocks_for(&self, range: impl RangeBounds<usize>) -> Option<NonNull<[u8]>> { self.blocks.range(range) }

	fn small_allocate(&self, blocks: NonZero<BitStorageIndex>) -> Result<NonNull<[u8]>, AllocError> {
		assert!(
			(2..(BitStorage::CAPACITY)).contains(&blocks.get()),
			"blocks must be between 2 and {}",
			BitStorage::CAPACITY
		);

		let mut free_list = self.free_list.borrow_mut();

		// Test within the current word boundaries
		if let Some(range) = free_list.retrive_contiguous_fixed(blocks) {
			debug!("Found contiguous blocks in free list: {:?}", range);
			return self.blocks_for(range).ok_or_else(error::oom);
		}

		// Next, try allocations that cross a word
		self.blocks_for(
			free_list
				.retrive_contiguous_variable(NonZero::<usize>::from(blocks))
				.ok_or_else(error::oom)?,
		)
		.ok_or_else(error::oom)
	}

	fn large_allocate(&self, blocks: NonZero<usize>) -> Result<NonNull<[u8]>, AllocError> {
		assert!(blocks.get() >= 64, "blocks must be 64 or more");

		let mut free_list = self.free_list.borrow_mut();

		if self.start_storage_idx.get() == free_list.len() {
			// No free blocks available
			assert!(free_list.all_used());
			return Err(error::oom());
		}

		let free_blocks = free_list
			.retrive_contiguous_variable(blocks) // start = start_idx * 64
			.ok_or_else(error::oom)?;

		// Allocate those bits
		Ok(NonNull::slice_from_raw_parts(
			unsafe { self.blocks.ptr.byte_add(free_blocks.start * self.block_layout().size()) },
			free_blocks.len() * self.block_layout().size(),
		))
	}

	///	Tries to allocate "blocks" `count` at the exact position indicated by the
	///	position `block_index` which is usually a combination of `storage_idx/bit_idx`.
	/// If it succeeds it returns a pointer to the allocated memory.
	/// Otherwise, returns a the next position to search.
	fn allocate_at(&self, block_idx: usize, count: NonZero<usize>) -> Result<NonNull<[u8]>, usize> {
		let mut free_list = self.free_list.borrow_mut();

		let storage_idx = block_idx / BitStorage::CAPACITY as usize;
		let bit_idx = (block_idx % BitStorage::CAPACITY as usize) as BitStorageIndex;

		assert!(
			storage_idx < free_list.vec_len(),
			"Word index out of bounds: {storage_idx} >= {}",
			free_list.vec_len()
		);
		assert!(
			bit_idx < BitStorage::CAPACITY,
			"Bit index out of bounds: {bit_idx} >= {}",
			BitStorage::CAPACITY as usize
		);

		if bit_idx as usize + count.get() <= BitStorage::CAPACITY as usize {
			let storage = unsafe { free_list.get_unchecked_mut(storage_idx) };
			let bit_range = bit_idx..(bit_idx + count.get() as BitStorageIndex);
			let blocks_free = storage.many(free_list::SLOT_FREE, bit_range.clone());

			return match blocks_free {
				true => {
					storage.set_range(bit_range, free_list::SLOT_USED);
					Ok(self.blocks_for(block_idx..(block_idx + count.get())).unwrap())
				},
				false => {
					// Can't allocate, make a suggestion
					match bit_idx + count.get() as BitStorageIndex {
						// If we can't allocate the rest of this control word, return a suggestion.
						BitStorage::CAPACITY => Err(storage_idx + 1),
						// We can allocate the rest of this control word, but we first need to
						// make sure we can allocate the tail.
						_ => Err(components_to_block_idx(storage_idx, bit_idx) + count.get()),
					}
				},
			};
		}

		// Allocation spans two storages or more

		if !free_list[storage_idx].many(free_list::SLOT_FREE, bit_idx..) {
			// We can't allocate the rest of this control word, return a suggestion.
			return Err(storage_idx + 1);
		}

		// We can allocate the rest of this storage, but we first need to
		// make sure we can allocate the tail.
		if storage_idx + 1 == free_list.vec_len() {
			// No more memory
			return Err(free_list.vec_len());
		}

		match self.allocate_at(
			components_to_block_idx(storage_idx + 1, 0),
			NonZero::new(count.get() - BitStorage::CAPACITY as usize + bit_idx as usize).unwrap(),
		) {
			Ok(ptr) => Ok(ptr),
			// Failed, return a suggestion that skips this whole run.
			Err(hint) => Err(hint),
		}
	}
}

impl<P: Policies, A: Allocator> BitmappedBlock<P, A, true> {
	fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		const MAX_SMALL_CAPACITY: usize = BitStorage::CAPACITY as usize - 1;

		let padded_layout = layout.pad_to_align();

		if padded_layout.size() > self.byte_size() {
			debug!(
				"Requested layout size {} exceeds available size {}",
				padded_layout.size(),
				self.byte_size()
			);
			return Err(error::oom());
		}

		if padded_layout.align() > self.block_layout().align() {
			return Err(error::invalid_layout(error::InvalidAlignment(padded_layout.align())));
		}

		let blocks = NonZero::new(padded_layout.size().div_ceil(self.block_layout().size()))
			.ok_or_else(|| error::invalid_layout(error::InvalidSize(padded_layout.size())))?;

		info!("Allocating {} blocks", blocks.get());

		let res = match blocks.get() {
			1 => {
				let mut free_list = self.free_list.borrow_mut();

				let (storage_idx, storage) = free_list
					.iter_mut()
					.enumerate()
					.skip(self.start_storage_idx.get())
					.find(|(_, b)| !b.all(free_list::SLOT_USED))
					.ok_or_else(error::oom)?;

				let bit_idx = storage.first_one().ok_or_else(error::oom)? as BitStorageIndex;
				assert!(storage.get(bit_idx) == free_list::SLOT_FREE, "Corrupted bitmap");
				storage.set(bit_idx, free_list::SLOT_USED);

				if storage_idx == self.start_storage_idx.get() {
					self.adjust_start_idx();
				}

				let block_idx = storage_idx * BitStorage::CAPACITY as usize + bit_idx as usize;
				self.blocks.get_block(block_idx).ok_or_else(error::oom)
			},
			2..=MAX_SMALL_CAPACITY => {
				self.small_allocate(unsafe { NonZero::new_unchecked(blocks.get() as BitStorageIndex) })
			},
			_ => self.large_allocate(blocks),
		}?;

		// adjustFreshBit((result.ptr - _payload.ptr) / blockSize + blocks);

		Ok(NonNull::slice_from_raw_parts(res.cast::<u8>(), padded_layout.size()))
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError> {
		match NonZero::new(new_layout.size()) {
			None => {
				unsafe { self.deallocate(ptr, old_layout) };
				Ok(NonNull::slice_from_raw_parts(NonNull::dangling(), 0))
			},
			Some(new_size) => {
				if new_layout.align() <= old_layout.align() && self.resize(ptr, old_layout, new_size, zeroed).is_ok() {
					return Ok(NonNull::slice_from_raw_parts(ptr, new_layout.size()));
				}

				let new_ptr = self.allocate(new_layout, false)?;
				match new_layout.size() < old_layout.size() {
					// shrink
					true => unsafe { new_ptr.cast::<u8>().copy_from_nonoverlapping(ptr, new_layout.size()) },
					// grow
					false => {
						unsafe { new_ptr.cast::<u8>().copy_from_nonoverlapping(ptr, old_layout.size()) };

						if zeroed {
							// SAFETY: We own the block and it is valid to fill it with zeros.
							unsafe {
								new_ptr
									.cast::<u8>()
									.add(old_layout.size())
									.write_bytes(0, new_layout.size() - old_layout.size())
							};
						}
					},
				}

				Ok(new_ptr)
			},
		}
	}

	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
		zeroed: bool,
	) -> Result<(), AllocError> {
		let old_size = layout.size();
		let new_size = new_size.get();

		if old_size == new_size {
			// No need to reallocate, just return
			return Ok(());
		}

		// To simplify matters, refuse to expand buffers that don't start at a block start
		// (this may be the case for blocks allocated with alignedAllocate).
		// if ((b.ptr - _payload.ptr) % blockSize) return false;

		// Check if the pointer is aligned to a block start
		let block_size = self.block_layout().size();

		let old_block_count = old_size.div_ceil(block_size);
		let new_block_count = new_size.div_ceil(block_size);

		if old_block_count == new_block_count {
			// No need to reallocate, just return
			return Ok(());
		}

		let offset = ptr.addr().get() - self.blocks.ptr.addr().get();

		let block_idx = offset / block_size;
		let block_range = block_idx..(block_idx + old_block_count);

		// Shrink case

		if new_block_count < old_block_count {
			// Release the excess blocks
			let delta = old_block_count - new_block_count;
			unsafe { self.free_list.borrow_mut() }.release_contigous(block_idx + new_block_count, delta);
			return Ok(());
		}

		// Expand case
		// debug_assert!(offset % block_size == 0, "Pointer not aligned to block start");

		let end_storage_idx = block_range.end / BitStorage::CAPACITY as usize;
		let bit_idx = (block_range.end % BitStorage::CAPACITY as usize) as BitStorageIndex;

		let Ok(new_ptr) = self.allocate_at(
			components_to_block_idx(end_storage_idx, bit_idx),
			// SAFETY: We checked earlier if `new_block_count` is equal to `old_block_count`
			unsafe { NonZero::new_unchecked(new_block_count - old_block_count) },
		) else {
			trace!("Not enough space to expand the block at the given position");
			return Err(AllocError);
		};

		// Expansion successful
		debug_assert!(
			new_ptr.cast::<u8>() == unsafe { ptr.byte_add(old_size) },
			"Allocated pointer must come right after the old pointer"
		);

		if zeroed {
			// SAFETY: We own the block and it is valid to fill it with zeros.
			unsafe { new_ptr.cast::<u8>().write_bytes(0, new_size - old_size) };
		}

		// b = b.ptr[0 .. b.length + delta];
		// adjust_fresh_bit(block_idx + new_block_count);

		Ok(())
	}
}

unsafe impl<P: Policies, A: Allocator> Allocator for BitmappedBlock<P, A, true> {
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, true) }

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let block_idx = (ptr.addr().get() - self.blocks.ptr.addr().get()) / self.block_layout().size();
		self.free_list
			.borrow_mut()
			.release_contigous(block_idx, layout.size() / self.block_layout().size());
	}

	#[inline]
	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, false) }
	}

	#[inline]
	unsafe fn grow_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, true) }
	}

	#[inline]
	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, false) }
	}

	#[inline]
	unsafe fn grow_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size, false) }
	}

	#[inline]
	unsafe fn grow_zeroed_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size, true) }
	}

	#[inline]
	unsafe fn shrink_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size, false) }
	}
}

impl<P: Policies, A: Allocator> BitmappedBlock<P, A, false> {}

impl<P: Policies, A: Allocator> BitmappedBlock<P, A, false> {
	fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		let layout = layout.pad_to_align();

		let is_invalid_size = layout.size() > self.block_layout().size();
		let is_invalid_alignment = layout.align() > self.block_layout().align();
		if is_invalid_size || is_invalid_alignment {
			match is_invalid_size {
				true => return Err(error::invalid_layout(error::InvalidSize(layout.size()))),
				false if is_invalid_alignment => {
					return Err(error::invalid_layout(error::InvalidAlignment(layout.align())));
				},
				_ => {},
			}
		}

		// let mut free_list =
		// 	ManuallyDrop::new(unsafe { BitVecFreeList::<_>::from_raw_parts(self.free_list.get(), &self.parent) });
		let mut free_list = self.free_list.borrow_mut();

		let index = free_list.retrive().ok_or_else(error::oom)?;
		let block = self.blocks.get_block(index).ok_or_else(error::out_of_bounds)?;

		if zeroed {
			// SAFETY: We own the block and it is valid to fill it with zeros.
			unsafe { block.cast::<u8>().write_bytes(0, block.len()) };
		}

		Ok(block)
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError> {
		if old_layout.size() == new_layout.size() {
			return Ok(NonNull::slice_from_raw_parts(ptr, new_layout.size()));
		}

		let new_ptr = self.allocate(new_layout, zeroed)?;
		let size_to_copy = usize::min(old_layout.size(), new_layout.size());

		if size_to_copy > 0 {
			unsafe { new_ptr.cast::<u8>().copy_from_nonoverlapping(ptr, size_to_copy) };
		}

		Ok(new_ptr)
	}

	/// Resizes the block in place, if possible.
	/// If the `new_layout` does not fit in the block, it returns an error.
	/// If the `new_layout` fits inside the block, it just returns Ok(()),
	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<(), AllocError> {
		if old_layout.size() == new_layout.size() {
			return Ok(());
		}

		if new_layout.size() > self.block_layout().size() {
			return Err(error::invalid_layout(error::InvalidSize(new_layout.size())));
		}

		if new_layout.size() < old_layout.size() {
			// We are shrinking, just return ok
			return Ok(());
		}

		// We are growing, we need to check if the pointer is aligned to a block start.
		// Check if the pointer is aligned to a block start
		// - If it is not we need to check if the pointer is within the block.
		// - If it is, we can just return ok.
		let block_size = self.block_layout().size();
		let offset = ptr.addr().get() - self.blocks.ptr.addr().get();

		match offset % block_size {
			// Pointer is aligned to a block start, we can proceed
			0 => {
				if zeroed {
					// SAFETY: We own the block and it is valid to fill it with zeros.
					unsafe { ptr.byte_add(old_layout.size()).cast::<u8>().write_bytes(0, new_layout.size()) };
				}

				Ok(())
			},
			// Pointer is not aligned to a block start, we need to check if the `new_layout` fits in the block.
			offset => {
				let padded_layout = new_layout.pad_to_align();

				match offset + padded_layout.size() > block_size {
					true => {
						debug!(
							"Requested layout size {} exceeds available size {}",
							padded_layout.size(),
							block_size
						);

						Err(error::oom())
					},
					false => {
						// Pointer is within the block, we can proceed
						if zeroed {
							// SAFETY: We own the block and it is valid to fill it with zeros.
							unsafe {
								ptr.byte_add(old_layout.size())
									.cast::<u8>()
									.write_bytes(0, padded_layout.size())
							};
						}

						Ok(())
					},
				}
			},
		}
	}
}

unsafe impl<P: Policies, A: Allocator> Allocator for BitmappedBlock<P, A, false> {
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, true) }

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, _layout: Layout) {
		let block_idx = (ptr.addr().get() - self.blocks.ptr.addr().get()) / self.block_layout().size();

		match Self::SHARED {
			true => {
				let storage_idx = block_idx / BitStorage::CAPACITY as usize;
				let bit_idx = block_idx % BitStorage::CAPACITY as usize;

				let storage = unsafe { self.free_list.borrow_mut().ptr.as_non_null_ptr().add(storage_idx).as_ref() };

				let storage =
					unsafe { core::mem::transmute::<&BitStorage, &<RawBitStorage as Primitive>::Atomic>(storage) };

				let mut current = storage.load(Ordering::Relaxed);
				while let Err(next) = storage.compare_exchange_weak(
					current,
					current & !(1 << ((BitStorage::CAPACITY as RawBitStorage) - (bit_idx as RawBitStorage))),
					Ordering::AcqRel,
					Ordering::Relaxed,
				) {
					current = next
				}
			},
			false => self.free_list.borrow_mut().release(block_idx),
		}
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Blocks {
	block_layout: Layout,
	// [[u8; block_size]; len]
	ptr: NonNull<u8>,
	len: usize,
}

impl Blocks {
	pub fn get_block(&self, index: usize) -> Option<NonNull<[u8]>> {
		if index >= self.len {
			return None;
		}

		let ptr = NonNull::slice_from_raw_parts(
			unsafe { self.ptr.cast::<u8>().byte_add(index * self.block_layout.size()) },
			self.block_layout.size(),
		);

		assert!(
			saga_core::ptr::is_aligned_to(ptr.as_ptr(), Alignment::from_layout(&self.block_layout)),
			"Block pointer not aligned to: {:?}",
			Alignment::from_layout(&self.block_layout),
		);

		Some(ptr)
	}

	pub fn range(&self, range: impl RangeBounds<usize>) -> Option<NonNull<[u8]>> {
		let start_idx = match range.start_bound() {
			Bound::Included(&i) => i,
			Bound::Excluded(&i) => i - 1,
			Bound::Unbounded => 0,
		};

		let end_idx = match range.end_bound() {
			Bound::Included(&i) => i,
			Bound::Excluded(&i) => i - 1,
			Bound::Unbounded => self.len - 1,
		};

		assert!(
			start_idx <= end_idx,
			"Start index must be less than or equal to end index: {start_idx} <= {end_idx}"
		);
		assert!(end_idx < self.len, "End index out of bounds: {end_idx} >= {}", self.len);

		let count = end_idx - start_idx + 1;

		if count == 0 {
			return None;
		}

		match end_idx <= self.len {
			true => Some(NonNull::slice_from_raw_parts(
				unsafe { self.ptr.cast::<u8>().byte_add(start_idx * self.block_layout.size()) },
				count * self.block_layout.size(),
			)),
			// This could happen if we have more control bits than available memory.
			// That's possible because the control bits are rounded up to fit in
			// 64-bit words.
			false => None,
		}
	}
}

fn components_to_block_idx(storage_idx: usize, bit_idx: BitStorageIndex) -> usize {
	assert!(
		bit_idx < BitStorage::CAPACITY,
		"Bit index out of bounds: {bit_idx} >= {}",
		BitStorage::CAPACITY as usize
	);

	storage_idx * BitStorage::CAPACITY as usize + bit_idx as usize
}

struct BitmappedBlockLayout {
	layout: Layout,
	free_list_buffer_offset: usize,
	blocks_offset: usize,
}

impl BitmappedBlockLayout {
	const fn new(block_layout: Layout, count: usize) -> Result<Self, LayoutError> {
		/// Calculates the total allocation size needed for a BitmappedBlock given the block size,
		/// capacity, and minimum alignment.
		///
		/// - `block_size`: The size of each block in bytes.
		/// - `capacity`: capacity is the number of blocks that the BitmappedBlock should be able to hold.
		/// - `min_alignment`: The minimum alignment required for the blocks.
		fn total_allocation(block_layout: Layout, blocks: usize) -> Result<Layout, LayoutError> {
			let bitvec_storage_count = blocks.div_ceil(BitStorage::CAPACITY as usize);

			let initial_alignment = usize::min(
				1,
				1 << usize::min(
					31,
					(bitvec_storage_count * RawBitStorage::SIZE).trailing_zeros() as usize,
				),
			);

			let max_slack = match block_layout.align() <= initial_alignment {
				true => 0,
				false => block_layout.align() - initial_alignment,
			};

			Layout::from_size_align(
				bitvec_storage_count * RawBitStorage::SIZE + block_layout.size() * blocks,
				usize::max(block_layout.align(), RawBitStorage::ALIGNMENT.as_usize()),
			)
		}

		let free_list_buffer_layout = try_err!(Layout::array::<BitStorage>(
			count.div_ceil(BitStorage::CAPACITY as usize)
		));
		let (blocks_layout, _) = try_err!(layout_repeat(&block_layout, count));

		let (layout, free_list_buffer_offset) = (free_list_buffer_layout, 0);
		let (layout, blocks_offset) = try_err!(layout.extend(blocks_layout));

		Ok(Self {
			layout,
			free_list_buffer_offset,
			blocks_offset,
		})
	}
}

mod free_list {
	// region: BitVecFreeList

	use saga_core::{
		fmt::{self, Debug},
		mem::ManuallyDrop,
		num::NonZero,
		ops::{Deref, DerefMut, Range},
		ptr::{self, NonNull},
	};

	use saga_core::log::{debug, trace};
	use saga_core::{
		alloc::{AllocError, Allocator},
		ptr::Unique,
		scope_guard::ScopeGuard,
	};

	use crate::{
		EmptyAllocator,
		Global,
		Vec,
		allocator::bitmapped_block::{BitStorage, BitStorageIndex},
	};

	pub const SLOT_FREE: bool = false;
	pub const SLOT_USED: bool = true;

	// Bit disposition is LSB=0 (rightmost, little endian).
	pub struct BitVecFreeListUnmanaged {
		pub ptr: Unique<BitStorage>,
		pub bit_capacity: usize,
		pub len: usize,
	}

	impl BitVecFreeListUnmanaged {
		pub const fn new() -> Self {
			Self {
				ptr: Unique::dangling(),
				bit_capacity: 0,
				len: 0,
			}
		}

		pub const fn from_buffer(ptr: NonNull<[BitStorage]>) -> Self {
			let (ptr, len) = (ptr.cast::<BitStorage>(), ptr.len());
			unsafe { ptr.write_bytes(BitStorage::with_value(SLOT_FREE).bits() as u8, len) };

			Self {
				ptr: unsafe { Unique::new_unchecked(ptr.as_ptr()) },
				bit_capacity: len * BitStorage::CAPACITY as usize,
				len: len * BitStorage::CAPACITY as usize,
			}
		}

		pub unsafe fn drop_in_place(&mut self, allocator: impl Allocator) {
			drop(unsafe {
				Vec::from_parts_in(
					self.ptr.as_non_null_ptr(),
					self.vec_len(),
					self.vec_capacity(),
					allocator,
				)
			});
		}
	}

	impl BitVecFreeListUnmanaged {
		#[inline(always)]
		pub const fn len(&self) -> usize { self.len }

		#[inline(always)]
		pub const fn is_empty(&self) -> bool { self.len() == 0 }

		#[inline(always)]
		pub unsafe fn set_len(&mut self, len: usize) {
			debug_assert!(len <= self.bit_capacity, "Length exceeds bit capacity");
			self.len = len;
		}

		#[inline(always)]
		pub const fn bit_capacity(&self) -> usize { self.bit_capacity }

		#[inline(always)]
		pub const fn vec_len(&self) -> usize {
			self.len.next_multiple_of(BitStorage::CAPACITY as usize) / BitStorage::CAPACITY as usize
		}

		/// This is the number of slots, not bits
		#[inline(always)]
		pub const fn vec_capacity(&self) -> usize {
			self.bit_capacity.next_multiple_of(BitStorage::CAPACITY as usize) / BitStorage::CAPACITY as usize
		}

		#[inline(always)]
		pub const fn as_slice(&self) -> &[BitStorage] {
			unsafe { core::slice::from_raw_parts(self.ptr.as_ptr(), self.vec_capacity()) }
		}

		#[inline(always)]
		pub fn as_mut_slice(&mut self) -> &mut [BitStorage] {
			unsafe { core::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.vec_capacity()) }
		}

		#[must_use]
		#[inline]
		pub fn any_free(&self) -> bool { self.as_slice().iter().any(|slot| slot.any(SLOT_FREE)) }

		#[inline]
		pub fn all_used(&self) -> bool { self.as_slice().iter().all(|slot| slot.all(SLOT_USED)) }

		#[inline]
		pub fn all_free(&self) -> bool { self.as_slice().iter().all(|slot| slot.all(SLOT_FREE)) }

		#[inline]
		pub fn find_free(&self) -> Option<usize> {
			self.as_slice().iter().enumerate().find_map(|(index, slot)| {
				slot.iter_matches(SLOT_FREE)
					.next()
					.map(|bit_idx| index * BitStorage::CAPACITY as usize + bit_idx as usize)
			})
		}

		pub fn find_free_after(&self, start: usize, count: NonZero<usize>) -> Option<Range<usize>> {
			if start >= self.len() {
				return None;
			}

			let required_contiguous_storages = NonZero::new(count.get() / BitStorage::CAPACITY as usize);
			match required_contiguous_storages.map(NonZero::get) {
				Some(required_contiguous_storages) => {
					trace!("Required {required_contiguous_storages} contiguous storages",);

					if required_contiguous_storages > self.vec_capacity() {
						return None; // Not enough storages available
					}

					let required_contiguous_bits = count.get() % BitStorage::CAPACITY as usize;
					trace!("Finding {required_contiguous_storages} contiguous slots");

					let mut contiguous = 0;
					let mut end_idx = None;
					for (storage_idx, storage) in self.iter().enumerate() {
						match storage.all(SLOT_FREE) {
							true => {
								contiguous += 1;
								// We need to check in the next iteration, after we have enough contiguous storages,
								// and not in the current one (that's why we use `>` here),
								// if we have enough contiguous bits to satisfy the request
								if contiguous > required_contiguous_storages {
									match storage.bits().trailing_ones() as usize >= required_contiguous_bits {
										true => {
											end_idx = Some(storage_idx);
											break;
										},
										false => contiguous = 0,
									}
								}
							},
							false => contiguous = 0,
						}
					}

					let end_storage = end_idx? + 1;
					let start_storage = end_storage - required_contiguous_storages;

					let start_slot = start_storage * BitStorage::CAPACITY as usize;
					let end_slot = (end_storage - 1) * BitStorage::CAPACITY as usize + required_contiguous_bits;

					// Since we can overallocate as the capacity is rounded up to the nearest multiple of `Storage::BITS`,
					// we need to check if the end slot is within the capacity
					match end_slot < self.len {
						true => {
							debug!("Found contiguous slots: {start_slot}..{end_slot}");
							Some(start_slot..(end_slot + 1))
						},
						false => None,
					}
				},
				None => {
					let start_storage = start / BitStorage::CAPACITY as usize;

					let mut iter = self
						.iter()
						.enumerate()
						.skip(start_storage)
						.filter(|(_, slot)| slot.any(SLOT_FREE));

					let (storage_idx, storage) = iter.next()?;
					trace!(target: "BitSetFreeList::find_after", "Checking storage {storage:#066b} at index {storage_idx}");

					let start_bit = (start % BitStorage::CAPACITY as usize) as BitStorageIndex;
					for bit_idx in (start_bit..(BitStorage::CAPACITY as BitStorageIndex)).step_by(count.get()) {
						let range = bit_idx..(bit_idx + count.get() as BitStorageIndex);
						if storage.many(SLOT_FREE, range.clone()) {
							trace!(target: "BitSetFreeList::find_after", "Found free slots in range {:?}", &range);

							let slot_idx = (storage_idx * (BitStorage::CAPACITY as usize)) + bit_idx as usize;
							return Some(slot_idx..slot_idx + count.get());
						}
					}

					for (storage_idx, storage) in iter {
						trace!(target: "BitSetFreeList::find_after", "Checking storage {storage:#066b} at index {storage_idx}");

						for bit_idx in (0..(BitStorage::CAPACITY as BitStorageIndex)).step_by(count.get()) {
							let range = bit_idx..(bit_idx + count.get() as BitStorageIndex);
							if storage.many(SLOT_FREE, range.clone()) {
								trace!(target: "BitSetFreeList::find_after", "Found free slots in range {:?}", &range);

								let slot_idx = (storage_idx * (BitStorage::CAPACITY as usize)) + bit_idx as usize;
								return Some(slot_idx..slot_idx + count.get());
							}
						}
					}

					None
				},
			}
		}

		pub fn reserve(&mut self, additional: usize, alloc: impl Allocator) -> Result<(), AllocError> {
			let mut list = ScopeGuard::new(
				unsafe {
					ManuallyDrop::new(Vec::from_raw_parts_in(
						self.ptr.as_ptr(),
						self.vec_len(),
						self.vec_capacity(),
						alloc,
					))
				},
				|list| {
					// SAFETY: We are dropping the list, which is safe because we are not using it anymore
					let list = ManuallyDrop::into_inner(list);
					let (ptr, len, cap, _) = list.into_parts_with_alloc();
					assert!(len == cap, "Length must be equal to capacity: {len} != {cap}");

					self.ptr = Unique::from(ptr);
					self.bit_capacity = cap * BitStorage::CAPACITY as usize;
					// We don't need to update the length here since we are just reserving space and even though we initialize the slots
					// we don't actually change the length of the list because we are not allocating actual blocks, we are just initializing
					// the slots to be free.
				},
			);

			list.try_reserve_exact(additional).map_err(|_| AllocError)?;

			for _ in 0..additional {
				list.push(BitStorage::EMPTY);
			}

			assert!(
				list.len() == list.capacity(),
				"Capacity not equal to length: {} != {}",
				list.len(),
				list.capacity()
			);

			Ok(())
		}

		#[inline]
		pub fn release(&mut self, index: usize) { self.release_contigous(index, 1); }

		pub fn release_contigous(&mut self, start: usize, count: usize) {
			assert!(start < self.len(), "Index out of bounds: {start}");
			assert!(
				start + count <= self.len(),
				"Index + count out of bounds: {start} + {count}"
			);

			unsafe { self.release_contigous_unchecked(start, count) };
		}

		pub unsafe fn release_contigous_unchecked(&mut self, start: usize, count: usize) {
			debug_assert!(start < self.len(), "Index out of bounds: {start}");
			debug_assert!(
				start + count <= self.len(),
				"Index + count out of bounds: {start} + {count}"
			);

			let start_storage = start / BitStorage::CAPACITY as usize;
			let end_storage = (start + count - 1) / BitStorage::CAPACITY as usize;

			let start_bit = (start % BitStorage::CAPACITY as usize) as BitStorageIndex;
			let end_bit = ((start + count - 1) % BitStorage::CAPACITY as usize) as BitStorageIndex;

			let storages = self.as_mut_slice();
			match start_storage == end_storage {
				true => {
					let storage = unsafe { storages.get_unchecked_mut(start_storage) };
					storage.set_range(start_bit..=end_bit, SLOT_FREE);
				},
				false => {
					let mut iter = storages.iter_mut().skip(start_storage).take(end_storage - start_storage + 1);

					// First slot
					if let Some(storage) = iter.next() {
						storage.set_range(start_bit.., SLOT_FREE);
					};

					// Last slot
					if let Some(storage) = iter.next_back() {
						storage.set_range(..=end_bit, SLOT_FREE);
					}

					// Slots in between
					for storage in iter {
						*storage = BitStorage::EMPTY;
					}
				},
			}
		}

		pub fn retrive(&mut self) -> Option<usize> {
			self.retrive_contiguous_fixed(unsafe { NonZero::new_unchecked(1) })
				.map(|r| r.start)
		}

		/// Returns the range of slots that are free in the list, or None if no free slots are available.
		pub fn retrive_contiguous_fixed(&mut self, count: NonZero<BitStorageIndex>) -> Option<Range<usize>> {
			let count = count.get();

			let range = self
				.iter_mut()
				.enumerate()
				.filter(|(_, storage)| storage.any(SLOT_FREE))
				.find_map(|(storage_idx, storage)| {
					if *storage == BitStorage::EMPTY {
						storage.set_range(..count, SLOT_USED);
						let start = storage_idx * (BitStorage::CAPACITY as usize);
						return Some(start..(start + count as usize));
					}

					(0..BitStorage::CAPACITY as BitStorageIndex)
						.step_by(count as usize)
						.find_map(|bit_idx| {
							storage.many(SLOT_FREE, bit_idx..(bit_idx + count)).then(|| {
								storage.set_range(bit_idx..(bit_idx + count), SLOT_USED);
								let start = storage_idx * (BitStorage::CAPACITY as usize) + (bit_idx as usize);
								start..(start + count as usize)
							})
						})
				});

			self.len -= count as usize;

			range
		}

		/// Returns the range of slots that are free in the list, or None if no free slots are available.
		pub fn retrive_contiguous_variable(&mut self, count: NonZero<usize>) -> Option<Range<usize>> {
			// FIXME: We check for contiguous blocks that occupy multiple `BitArray` blocks,
			// but we should check in between word boundaries as well.
			let free_range = self.find_free_after(0, count)?;

			let start_storage = free_range.start / BitStorage::CAPACITY as usize;
			let end_storage = free_range.end / BitStorage::CAPACITY as usize;
			let start_bit = (free_range.start % BitStorage::CAPACITY as usize) as BitStorageIndex;
			let end_bit = (free_range.end % BitStorage::CAPACITY as usize) as BitStorageIndex;

			let mut iter = self.iter_mut().skip(start_storage).take(end_storage - start_storage + 1);

			match (iter.next(), iter.next_back()) {
				// The range is within a single storage
				(Some(first), None) => first.set_range(start_bit..=end_bit, SLOT_USED),
				// The range spans multiple storages
				(Some(first), Some(last)) => {
					first.set_range(start_bit.., SLOT_USED);
					last.set_range(..=end_bit, SLOT_USED);

					for storage in iter {
						*storage = BitStorage::FULLY_USED;
					}
				},
				// The second tuple value (last element) can actually never anything but None,
				// in this case since we always ask for the first element and then the last element,
				// but the compiler checks for exhaustiveness so we have to use `_` and we can just return None here.
				(None, _) => return None, // No storages found
			};

			self.len -= count.get();

			Some(free_range)
		}
	}

	impl Deref for BitVecFreeListUnmanaged {
		type Target = [BitStorage];

		fn deref(&self) -> &Self::Target { self.as_slice() }
	}

	impl DerefMut for BitVecFreeListUnmanaged {
		fn deref_mut(&mut self) -> &mut Self::Target { self.as_mut_slice() }
	}

	impl Debug for BitVecFreeListUnmanaged {
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(&**self, f) }
	}

	pub struct BitVecFreeList<A: Allocator = Global> {
		raw: BitVecFreeListUnmanaged,
		alloc: A,
	}

	impl BitVecFreeList<EmptyAllocator> {
		pub const fn from_buffer(ptr: NonNull<[BitStorage]>) -> Self {
			BitVecFreeList {
				raw: BitVecFreeListUnmanaged::from_buffer(ptr),
				alloc: EmptyAllocator,
			}
		}
	}

	impl<A: Allocator> BitVecFreeList<A> {
		pub const fn new_in(alloc: A) -> Self {
			Self {
				raw: BitVecFreeListUnmanaged {
					ptr: Unique::dangling(),
					bit_capacity: 0,
					len: 0,
				},
				alloc,
			}
		}
	}

	impl<A: Allocator> Drop for BitVecFreeList<A> {
		fn drop(&mut self) {
			// SAFETY: We are dropping the list, which is safe because we are not using it anymore
			unsafe { Vec::from_raw_parts_in(self.raw.ptr.as_ptr(), self.vec_len(), self.vec_capacity(), &self.alloc) };
		}
	}

	impl<A: Allocator> BitVecFreeList<A> {
		#[inline(always)]
		pub const fn len(&self) -> usize { self.raw.len() }

		#[inline(always)]
		pub unsafe fn set_len(&mut self, len: usize) { self.raw.set_len(len); }

		#[inline(always)]
		pub const fn bit_capacity(&self) -> usize { self.raw.bit_capacity }

		#[inline(always)]
		pub const fn allocator(&self) -> &A { &self.alloc }

		#[inline(always)]
		pub const fn vec_len(&self) -> usize { self.raw.vec_len() }

		/// This is the number of slots, not bits
		#[inline(always)]
		pub const fn vec_capacity(&self) -> usize { self.raw.vec_capacity() }

		#[inline(always)]
		pub const fn is_empty(&self) -> bool { self.len() == 0 }

		#[inline(always)]
		pub fn any_free(&self) -> bool { self.raw.any_free() }

		#[inline(always)]
		pub fn all_used(&self) -> bool { self.raw.all_used() }

		#[inline(always)]
		pub fn all_free(&self) -> bool { self.raw.all_free() }

		#[inline(always)]
		pub fn find_free(&self) -> Option<usize> { self.raw.find_free() }

		#[inline(always)]
		pub fn find_free_after(&self, start: usize, count: NonZero<usize>) -> Option<Range<usize>> {
			self.raw.find_free_after(start, count)
		}

		#[inline(always)]
		pub fn reserve(&mut self, count: usize) -> Result<(), AllocError> { self.raw.reserve(count, &self.alloc) }

		#[inline(always)]
		pub fn release(&mut self, index: usize) { self.release_contigous(index, 1) }

		#[inline(always)]
		pub fn release_contigous(&mut self, start: usize, count: usize) { self.raw.release_contigous(start, count) }

		#[inline(always)]
		pub unsafe fn release_contigous_unchecked(&mut self, start: usize, count: usize) {
			self.raw.release_contigous_unchecked(start, count)
		}

		#[inline(always)]
		pub const fn as_slice(&self) -> &[BitStorage] { self.raw.as_slice() }

		#[inline(always)]
		pub fn as_mut_slice(&mut self) -> &mut [BitStorage] { self.raw.as_mut_slice() }

		#[inline(always)]
		pub fn retrive(&mut self) -> Option<usize> { self.raw.retrive() }

		/// Returns the range of slots that are free in the list, or None if no free slots are available.
		#[inline(always)]
		pub fn retrive_contiguous_fixed(&mut self, count: NonZero<BitStorageIndex>) -> Option<Range<usize>> {
			self.raw.retrive_contiguous_fixed(count)
		}

		/// Returns the range of slots that are free in the list, or None if no free slots are available.
		#[inline(always)]
		pub fn retrive_contiguous_variable(&mut self, count: NonZero<usize>) -> Option<Range<usize>> {
			self.raw.retrive_contiguous_variable(count)
		}

		#[inline(always)]
		pub const unsafe fn from_raw_parts(raw: BitVecFreeListUnmanaged, alloc: A) -> Self { Self { raw, alloc } }

		#[inline(always)]
		pub const fn into_raw_parts(self) -> (BitVecFreeListUnmanaged, A) {
			let raw = BitVecFreeListUnmanaged {
				// contiguous_slots_blocks: self.contiguous_slots_blocks,
				bit_capacity: self.raw.bit_capacity,
				ptr: self.raw.ptr,
				len: self.raw.len,
			};

			// SAFETY: We are not using the allocator anymore, so we can safely read it
			let alloc = unsafe { ptr::read(self.allocator()) };

			// We can't currently use `ManuallyDrop` since `Deref/DerefMut` aren't const so instead we read the fields first and then forget the struct
			core::mem::forget(self);

			(raw, alloc)
		}
	}

	impl<A: Allocator> Deref for BitVecFreeList<A> {
		type Target = [BitStorage];

		fn deref(&self) -> &Self::Target { self.as_slice() }
	}

	impl<A: Allocator> DerefMut for BitVecFreeList<A> {
		fn deref_mut(&mut self) -> &mut Self::Target { self.as_mut_slice() }
	}

	impl<A: Allocator + Default> Default for BitVecFreeList<A> {
		fn default() -> Self { Self::new_in(A::default()) }
	}

	impl<A: Allocator + Debug> Debug for BitVecFreeList<A> {
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(&**self, f) }
	}

	// endregion: BitVecFreeList
}

mod bit_storage {
	// https://graphics.stanford.edu/~seander/bithacks.html
	// https://ayende.com/blog/191201-B/finding-a-set-of-consecutive-cleared-bits-in-a-bitmap
	// https://lemire.me/blog/2018/02/21/iterating-over-set-bits-quickly/

	use saga_core::{
		fmt::{self, Debug},
		ops::{Bound, RangeBounds},
	};

	use saga_core::log::trace;

	pub type RawBitStorage = u64;
	pub type Index = u16;

	// TODO: Currently we use `LSB=0` (little endian) for the bit disposition. Maybe we should use `MSB=0` (big endian) instead?

	#[derive(PartialEq, Eq, Clone, Copy)]
	#[repr(transparent)]
	pub struct BitStorage(RawBitStorage);

	impl BitStorage {
		const UNSET: RawBitStorage = 0;
		const SET: RawBitStorage = 1;

		const ALL_UNSET: RawBitStorage = 0;
		const ALL_SET: RawBitStorage = RawBitStorage::MAX;

		pub const EMPTY: Self = Self(0);
		pub const FULLY_USED: Self = Self(u64::MAX);

		// The capacity is a u16 instead of u8 because of modern SIMD instructions that can handle up to 512 bits in a single operation (AVX-512, SVE).
		pub const CAPACITY: Index = RawBitStorage::BITS as Index;
		pub const MAX_idx: Index = Self::CAPACITY - 1;

		#[inline(always)]
		pub const fn new(storage: RawBitStorage) -> Self { Self(storage) }

		#[inline(always)]
		pub const fn bits(&self) -> RawBitStorage { self.0 }

		#[inline(always)]
		pub const fn into_bool_array(self) -> [bool; Self::CAPACITY as usize] {
			match self {
				Self::EMPTY => [false; Self::CAPACITY as usize],
				Self::FULLY_USED => [true; Self::CAPACITY as usize],
				_ => {
					let mut array = [false; Self::CAPACITY as usize];
					let mut iter = self.iter_ones();
					loop {
						let Some((next, index)) = iter.next_const() else { break };
						array[index as usize] = true;
						iter = next;
					}

					array
				},
			}
		}

		#[inline(always)]
		pub const fn with_value(value: bool) -> Self {
			match value {
				true => Self::FULLY_USED,
				false => Self::EMPTY,
			}
		}

		#[inline(always)]
		pub const fn inner(&self) -> RawBitStorage { self.0 }

		#[inline(always)]
		pub const fn is_empty(&self) -> bool { self.0 == 0 }

		pub const fn first_one(&self) -> Option<Index> {
			let index = self.0.trailing_zeros();
			match index < Self::CAPACITY as u32 {
				true => Some(index as Index),
				false => None,
			}
		}

		pub const fn first_zero(&self) -> Option<Index> {
			let index = self.0.trailing_ones();
			match index < Self::CAPACITY as u32 {
				true => Some(index as Index),
				false => None,
			}
		}

		#[inline(always)]
		pub const fn all(&self, value: bool) -> bool {
			match value {
				true => self.0 == Self::ALL_SET,
				false => self.0 == Self::ALL_UNSET,
			}
		}

		#[inline(always)]
		pub const fn any(&self, value: bool) -> bool {
			match value {
				true => self.0 != Self::ALL_UNSET,
				false => self.0 != Self::ALL_SET,
			}
		}

		pub fn many<R>(&self, value: bool, range: R) -> bool
		where
			R: RangeBounds<Index>,
		{
			let (start, end) = match (range.start_bound(), range.end_bound()) {
				(Bound::Unbounded, Bound::Unbounded) => (0, Self::MAX_idx),
				(start, end) => {
					let start = match start.cloned() {
						Bound::Included(start) => start,
						Bound::Excluded(start) => start + 1,
						Bound::Unbounded => 0,
					};

					let end = match end.cloned() {
						Bound::Included(end) => end,
						Bound::Excluded(end) => end - 1,
						Bound::Unbounded => Self::MAX_idx,
					};

					match start > end {
						true => (end, start),
						false => (start, end),
					}
				},
			};

			let mask = ((1 << (end - start + 1)) - 1) << start;
			match value {
				// true => {
				// let mask = ((1 << end) - 1) ^ ((1 << (start - 1)) - 1);
				// (self.0 & mask) == mask
				//}
				true => (self.0 & mask) == mask,
				false => (self.0 & mask) == Self::UNSET,
			}
		}

		#[inline(always)]
		pub fn set(&mut self, index: Index, value: bool) { self.replace(index, value); }

		#[inline(always)]
		pub fn set_range<R: RangeBounds<Index>>(&mut self, range: R, value: bool) {
			trace!(target: "Bitarray::set_range", "Before: {:#b}", self);

			match (range.start_bound(), range.end_bound()) {
				(Bound::Unbounded, Bound::Unbounded) => {
					// self.0 = if value { Self::ALL_SET } else { Self::ALL_UNSET };
					self.0 = (-(value as i64) as u64) & Self::ALL_SET;
				},
				(start, end) if start == end => match start {
					Bound::Included(index) => {
						self.replace(*index, value);
					},
					// We don't need to do anything for any other case because the range is empty
					_ => {},
				},
				(start, end) => {
					let start = match start.cloned() {
						Bound::Included(start) => start,
						Bound::Excluded(start) => start + 1,
						Bound::Unbounded => 0,
					};

					let end = match end.cloned() {
						Bound::Included(end) => end,
						Bound::Excluded(end) => end - 1,
						Bound::Unbounded => Self::MAX_idx,
					};

					let (start, end) = if start > end { (end, start) } else { (start, end) };
					assert!(end <= Self::MAX_idx, "Range out of bounds");

					let range_len = end - start + 1;
					match range_len {
						Self::CAPACITY => self.0 = (-(value as i64) as u64) & Self::ALL_SET,
						_ => {
							let mask = ((1u64 << range_len) - 1) << start;
							self.0 = (self.0 & !mask) | ((-(value as i64) as u64) & mask);
						},
					}
				},
			}

			trace!(target: "Bitarray::set_range", "After: {:#b}", self);
		}

		#[inline(always)]
		pub fn replace(&mut self, index: Index, value: bool) -> bool {
			assert!(index <= Self::MAX_idx, "Index out of bounds");
			unsafe { self.replace_unchecked(index, value) }
		}

		#[inline]
		pub unsafe fn replace_unchecked(&mut self, index: Index, value: bool) -> bool {
			debug_assert!(index <= Self::MAX_idx, "Index out of bounds");

			let mask = Self::SET << index as RawBitStorage;
			let old_value = self.0 & mask != Self::UNSET;

			self.0 = (self.0 & !mask) | ((-(value as i64) as RawBitStorage) & mask);

			old_value
		}

		#[inline(always)]
		pub const fn iter_matches(&self, value: bool) -> impl ExactSizeIterator<Item = Index> + use<> {
			match value {
				true => self.iter_ones(),
				false => self.iter_zeros().iter,
			}
		}

		#[inline(always)]
		pub const fn iter_ones(&self) -> IterOnes { IterOnes::new(*self) }

		#[inline(always)]
		pub const fn iter_zeros(&self) -> IterZeros { IterZeros::new(*self) }

		#[inline(always)]
		pub const fn toggle_all(self) -> Self { Self(!self.0) }

		#[inline(always)]
		pub const fn clear(&mut self) { self.0 = Self::ALL_UNSET; }

		#[inline(always)]
		pub fn get(&self, index: Index) -> bool {
			assert!(index <= Self::MAX_idx, "Index out of bounds");
			unsafe { self.get_unchecked(index) }
		}

		#[inline(always)]
		pub unsafe fn get_unchecked(&self, index: Index) -> bool {
			debug_assert!(index <= Self::MAX_idx, "Index out of bounds");
			self.0 & (Self::SET << index as RawBitStorage) != Self::UNSET
		}
	}

	impl Default for BitStorage {
		#[inline(always)]
		fn default() -> Self { Self::EMPTY }
	}

	impl fmt::Display for BitStorage {
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
			f.debug_list().entries((0..=Self::MAX_idx).map(|i| self.get(i))).finish()
		}
	}

	impl fmt::Binary for BitStorage {
		#[inline(always)]
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Binary::fmt(&self.0, f) }
	}

	impl Debug for BitStorage {
		#[inline(always)]
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
			match *self {
				Self::EMPTY => f.write_str("BitArray::EMPTY"),
				Self::FULLY_USED => f.write_str("BitArray::FULLY_USED"),
				_ if f.alternate() => write!(f, "BitArray({:#066b})", self.0),
				_ => write!(f, "BitArray({:066b})", self.0),
			}
		}
	}

	#[derive(Debug, Clone, Copy)]
	pub struct IterOnes {
		array: BitStorage,
	}

	impl IterOnes {
		#[inline(always)]
		pub const fn new(array: BitStorage) -> Self { Self { array } }

		pub const fn next_const(self) -> Option<(Self, Index)> {
			if self.array.is_empty() {
				return None;
			}

			let storage = self.array.0;
			let t = storage & (storage as i64).wrapping_neg() as u64;
			let bit_idx = storage.trailing_zeros();

			Some((
				Self {
					array: BitStorage::new(storage ^ t),
				},
				bit_idx as Index,
			))
		}
	}

	impl Iterator for IterOnes {
		type Item = Index;

		#[inline]
		fn next(&mut self) -> Option<Self::Item> {
			let (next, bit_idx) = Self::next_const(*self)?;
			*self = next;
			Some(bit_idx)
		}
	}

	impl ExactSizeIterator for IterOnes {
		#[inline]
		fn len(&self) -> usize {
			let mut count = 0u8;
			let mut storage = self.array.0;

			while storage != 0 {
				count += 1;
				storage ^= storage & (storage as i64).wrapping_neg() as u64;
			}

			count as usize
		}
	}

	#[derive(Debug, Clone, Copy)]
	pub struct IterZeros {
		iter: IterOnes,
	}

	impl IterZeros {
		#[inline(always)]
		pub const fn new(array: BitStorage) -> Self {
			Self {
				iter: array.toggle_all().iter_ones(),
			}
		}
	}

	impl Iterator for IterZeros {
		type Item = Index;

		#[inline(always)]
		fn next(&mut self) -> Option<Self::Item> { Iterator::next(&mut self.iter) }
	}

	impl ExactSizeIterator for IterZeros {
		#[inline(always)]
		fn len(&self) -> usize { self.iter.len() }
	}

	pub struct Bit(pub BitStorage);
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::allocator::{FixedAllocator, FixedSizeAllocator, fixed_policies};

	use saga_core::{alloc::Allocator, ptr, try_unwrap};

	#[test]
	fn test_with_fixed_buffer() {
		test_log::env_logger::init();

		const BLOCK_LAYOUT: Layout = unsafe { Layout::from_size_align_unchecked(64, 64) };
		const BLOCK_SIZE: usize = BLOCK_LAYOUT.size();
		const BLOCK_ALIGNMENT: Alignment = Alignment::from_layout(&BLOCK_LAYOUT);
		const CAPACITY: usize = 100;
		// const FIXED_ALLOCATOR_SIZE: usize = try_unwrap!(calculate_min_allocation_size(BLOCK_LAYOUT, CAPACITY)).size();
		const FIXED_ALLOCATOR_SIZE: usize = 10_240; // 1 MiB

		#[repr(align(64))]
		struct LocalAllocator(#[allow(dead_code)] FixedSizeAllocator<FIXED_ALLOCATOR_SIZE, fixed_policies::Local>);

		let r = unsafe {
			core::mem::transmute::<_, &mut FixedSizeAllocator<FIXED_ALLOCATOR_SIZE, fixed_policies::Local>>(
				&mut LocalAllocator(FixedSizeAllocator::<FIXED_ALLOCATOR_SIZE, fixed_policies::Local>::new()),
			)
		};

		assert!(ptr::is_aligned_to(r.as_ptr(), BLOCK_ALIGNMENT));

		let allocator = BitmappedBlock::<BitmappedBlockPolicies<_, _>, _>::new_in(
			CAPACITY,
			PolicyDescriptor {
				block_policy: Const::<BLOCK_SIZE, { BLOCK_LAYOUT.align() }>::new(),
				threading_policy: Local::new(RefCell::new(State::new())),
			},
			&*r,
		)
		.unwrap();

		let b = allocator.allocate(Layout::from_size_align(100, 1).unwrap(), false).unwrap();
		assert!(
			ptr::is_aligned_to(b.as_ptr(), BLOCK_ALIGNMENT),
			"Pointer is not aligned: {b:?}"
		);

		assert!(b.len() >= 100, "Allocated size is not correct: {}", b.len());
	}

	#[test]
	fn test_small_allocate() {
		// let allocator = BitmappedBlock::<Global, (), 8>::new(64, 100, Global);
		// let blocks = NonZero::new(4).unwrap();
		// assert!(allocator.small_allocate(blocks).is_ok());
	}
}
