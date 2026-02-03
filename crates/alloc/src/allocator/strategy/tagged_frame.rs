#![allow(unstable_name_collisions)]

use saga_core::{
	alloc::{Layout, LayoutError},
	cell::{Cell, RefCell, RefMut},
	fmt::{Debug, Display},
	mem::{ManuallyDrop, MaybeUninit},
	num::NonZero,
	ops::{Bound, Deref, DerefMut, Range, RangeBounds},
	ptr::{self, NonNull},
	str,
};

use saga_core::{
	alloc::{LayoutExt, layout_repeat},
	cmp::usize,
	mem::Bytes,
	num::{NonMax, NonMaxUsize},
	ptr::Unique,
	try_err,
	try_unwrap,
};
use saga_core::log::{debug, info, trace};
use saga_sync::{Mutex, SpinMutex};

use crate::{
	AllocError,
	Allocator,
	Global,
	SizedTypeProperties,
	Vec,
	allocator::{
		BorrowedBufferAllocator,
		GrowthStrategy,
		bitmapped_block::{BitStorage, BitVecFreeList, BitVecFreeListUnmanaged, RawBitStorage, SLOT_FREE, SLOT_USED},
		error,
		fixed::Storage,
	},
	embedded_free_list::Index,
};

pub const DEFAULT_GPU_BLOCK_SIZE: usize = Bytes::MiB(1).as_bytes(); // 1 MiB
pub const DEFAULT_CPU_BLOCK_SIZE: usize = Bytes::KiB(16).as_bytes(); // 16 KiB

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaggedFrameArenaDescriptor<ABlocks: Allocator, ATags: Allocator> {
	pub block_layout: Layout,
	pub growth_strategy: GrowthStrategy,
	pub blocks_allocator: ABlocks,
	pub tag_arenas_allocator: ATags,
}

impl<ABlocks: Allocator + Default, ATags: Allocator + Default> Default for TaggedFrameArenaDescriptor<ABlocks, ATags> {
	fn default() -> Self {
		Self {
			block_layout: unsafe {
				Layout::from_size_align_unchecked(DEFAULT_CPU_BLOCK_SIZE, usize::LAYOUT.align() * 2)
			},
			blocks_allocator: ABlocks::default(),
			tag_arenas_allocator: ATags::default(),
			growth_strategy: GrowthStrategy::Linear,
		}
	}
}

// #[derive(PartialEq, Eq, PartialOrd, Ord)]
pub struct TaggedFrameHeap<ABlocks: Allocator = Global, ATags: Allocator = Global> {
	block_layout: Layout,
	contiguous_blocks: usize,

	blocks: SpinMutex<TaggedBlocksPool<ABlocks>>,
	tags_arena: SpinMutex<TagArena<ATags>>,
}

unsafe impl<ABlocks: Allocator + Send, ATags: Allocator + Send> Send for TaggedFrameHeap<ABlocks, ATags> {}
unsafe impl<ABlocks: Allocator + Sync, ATags: Allocator + Sync> Sync for TaggedFrameHeap<ABlocks, ATags> {}

impl TaggedFrameHeap {
	pub const fn new(block_layout: Layout) -> Self {
		Self {
			// alloc: Global,
			block_layout,
			// arenas_and_blocks: Mutex::new((TagArena::new_in(Global), TaggedBlocksPool::new_in(block_layout, Global))),
			contiguous_blocks: TaggedBlocksPool::<Global>::DEFAULT_CONTIGUOUS_BLOCKS,

			blocks: SpinMutex::new(TaggedBlocksPool::new_in(block_layout, Global)),
			tags_arena: SpinMutex::new(TagArena::new_in(Global)),
		}
	}
}

impl<ABlocks: Allocator, ATags: Allocator> TaggedFrameHeap<ABlocks, ATags> {
	pub const fn new_in(desc: TaggedFrameArenaDescriptor<ABlocks, ATags>) -> Self {
		let block_layout = desc.block_layout;

		// Safety:
		// Since we don't drop anything from the descriptor, this is safe. But if we were to drop the descriptor, the allocator reads would lead to undefined behavior.
		let mut desc = ManuallyDrop::new(desc);
		let raw_desc = ptr::from_mut(&mut desc).cast::<TaggedFrameArenaDescriptor<ABlocks, ATags>>();
		let blocks_allocator = unsafe { ptr::read(&(*raw_desc).blocks_allocator) };
		let tag_arenas_allocator = unsafe { ptr::read(&(*raw_desc).tag_arenas_allocator) };

		Self {
			block_layout,
			contiguous_blocks: TaggedBlocksPool::<ABlocks>::DEFAULT_CONTIGUOUS_BLOCKS,
			blocks: SpinMutex::new(TaggedBlocksPool::new_in(block_layout, blocks_allocator)),
			tags_arena: SpinMutex::new(TagArena::new_in(tag_arenas_allocator)),
		}
	}

	pub fn create_tag<'a>(&self) -> Tag<'a> { Tag::new(self.create_raw_tag()) }

	pub fn create_named_tag<'a>(&self, name: &'a str) -> Tag<'a> { Tag::new(self.create_raw_tag()).with_name(name) }

	pub fn create_raw_tag(&self) -> RawTag {
		let mut tags = self.tags_arena.lock();
		match tags.retrieve() {
			None => tags.create(),
			Some(tag) => tag,
		}
	}
}

impl<ABlocks: Allocator, ATags: Allocator> TaggedFrameHeap<ABlocks, ATags> {
	pub const fn block_layout(&self) -> Layout { self.block_layout }

	pub fn defragment(&mut self) {
		todo!("implement a defragmentation algorithm that deallocates a contiguous block that is unused")
	}

	pub fn allocate(&self, tag: impl AsRef<RawTag>, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let tag = tag.as_ref();

		let block_count = (layout.size() / self.block_layout.size()).max(1);

		let mut blocks = self.blocks.lock();

		// What are the cases we need to handle here?
		// 1. A new tag has been created and we need to create a new arena for it
		// 2. The tag has been deallocated
		// 3. The tag has been allocated and we need to allocate a new block for it

		// TODO:
		// 1. Get the next free block from the free list
		// 2. If the free list is empty, allocate a new block of memory
		// 3. If the free list is not empty, pop a block from the free list
		// 4. Set the tag arena to the new block

		trace!(target: "TaggedFrameArena::allocate", "Allocating {block_count} blocks for tag {tag:?} ");

		match blocks.retrive_contiguous(tag, block_count) {
			Err(RetriveError::NoMoreBlocks) => {
				blocks.grow()?;
				blocks.retrive_contiguous(tag, block_count).map_err(|_| AllocError)
			},
			Ok(block) => {
				debug!(target: "TaggedFrameArena::allocate", "Found contiguous blocks for {tag:?}");
				Ok(block)
			},
			err => {
				debug!(target: "TaggedFrameArena::allocate", "Failed {err:?} to find contiguous blocks for tag {tag:?}");
				Err(AllocError)
			},
		}
	}

	pub unsafe fn deallocate(&self, tag: impl AsRef<RawTag> + Display) {
		let raw_tag = tag.as_ref();
		// Free the block back to the allocator
		// According to the presentation the deallocation traverses a bitlist for all blocks associated with the tag
		trace!(target: "TaggedFrameArena::deallocate", "Deallocating {tag}");
		self.blocks.lock().release(raw_tag);

		trace!(target: "TaggedFrameArena::deallocate", "Deallocated blocks for {tag}");
		self.tags_arena.lock().release_unchecked(raw_tag);

		// let (tag_arenas, blocks) = &mut *self.arenas_and_blocks.lock().unwrap();
		// let tag_arenas = &mut *self.tags_arena.lock().unwrap();
		// {
		// 	let first_block = tag_arenas.get_mut(tag);
		// 	// Get the free list storage
		// 	let free_list_storage = InlineFreeListStorage::from_raw_parts_mut(
		// 		// NonNull::from(&blocks.blocks_list.as_mut().data), //
		// 		todo!(),
		// 		blocks.len,
		// 	);
		// 	let mut current_block = first_block.take(); // find the first arena with the given tag
		// 	while let Some(index) = current_block {
		// 		// Get the next block with the same tag
		// 		let next_block = free_list_storage.get_mut(&index).next.take();
		// 		// self.free_block.add(free_list_storage, index); // Add the block to the free list
		// 		current_block = next_block;
		// 	}
		// }
		// tag_arenas.release_unchecked(tag);
	}
}

impl<ABlocks: Allocator, ATags: Allocator> Debug for TaggedFrameHeap<ABlocks, ATags> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("TaggedFrameArena")
			.field("block_size", &self.block_layout)
			// .field("blocks", &self.blocks.)
			.finish()
	}
}

type TagArenaValue = Index<TaggedFrameArenaBlock>;

#[derive(Debug)]
pub enum TagArenaEntryValue {
	FreeListNext(Option<NonMax<usize>>),
	Occupied(Option<TagArenaValue>),
}

pub struct TagArenaEntry {
	value: TagArenaEntryValue,
	generation: NonMax<usize>,
}

pub struct TagArena<A: Allocator> {
	arena: Vec<TagArenaEntry, A>,
	free_list_head: Option<NonMax<usize>>,
}

impl<A: Allocator> TagArena<A> {
	pub const fn new_in(alloc: A) -> Self {
		Self {
			arena: Vec::new_in(alloc),
			free_list_head: None,
		}
	}

	pub fn create(&mut self) -> RawTag {
		self.arena.push(TagArenaEntry {
			value: TagArenaEntryValue::Occupied(None),
			generation: NonMax::<usize>::new(0).unwrap(),
		});

		assert!(self.arena.len() != usize::MAX, "Too many tags created");

		// SAFETY: We rely that `Vec::len()` can never exceed `isize::MAX` because of pointer offset
		// so we can safely use `NonMax::<usize>::new_unchecked()` here
		RawTag::new(unsafe { NonMax::<usize>::new_unchecked(self.arena.len() - 1) })
	}

	pub fn release(&mut self, tag: RawTag) { unsafe { self.release_unchecked(&tag) }; }

	pub unsafe fn release_unchecked(&mut self, tag: &RawTag) {
		trace!(target: "TagArena::release_unchecked", "Releasing: {:?}", tag);

		let new_head = tag.inner();
		let old_head = self.free_list_head;
		self.free_list_head = Some(new_head);

		unsafe {
			let entry = self.arena.get_unchecked_mut(new_head.get());
			*entry = TagArenaEntry {
				value: TagArenaEntryValue::FreeListNext(old_head),
				generation: entry.generation,
			}
		}

		trace!(target: "TagArena::release_unchecked", "Released: {:?} ", tag);
	}

	pub fn retrieve(&mut self) -> Option<RawTag> {
		let current_head = self.free_list_head?;
		let entry = self.arena.get_mut(current_head.get())?;
		match entry.value {
			TagArenaEntryValue::FreeListNext(next) => {
				self.free_list_head = next;
				self.arena[current_head.get()].value = TagArenaEntryValue::Occupied(None);
				// We rely that `Vec::len()` can never exceed `isize::MAX` so we can safely use `NonMax::<usize>::new_unchecked()` here
				Some(RawTag::new(unsafe {
					NonMax::<usize>::new_unchecked(current_head.get())
				}))
			},
			TagArenaEntryValue::Occupied { .. } => panic!("Occupied Entry in free list"),
		}
	}

	// pub fn get(&self, tag: &BlockTag) -> &Option<Index<TaggedFrameArenaBlock>> {
	// 	match unsafe { self.arena.get_unchecked(tag.get()) } {
	// 		TagArenaEntry::Occupied { value: index, .. } => index,
	// 		TagArenaEntry::Free { next: _ } => panic!("Trying to access freed block"),
	// 	}
	// }

	// pub fn get_mut(&mut self, tag: &BlockTag) -> &mut Option<Index<TaggedFrameArenaBlock>> {
	// 	match unsafe { self.arena.get_unchecked_mut(tag.get()) } {
	// 		TagArenaEntry::Occupied { value: index, .. } => index,
	// 		TagArenaEntry::Free { next: _ } => panic!("Trying to access freed block"),
	// 	}
	// }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum RetriveError {
	InvalidTag,
	NoMoreBlocks,
	MaxBlocksExceeded,
	AllocError,
}

impl From<AllocError> for RetriveError {
	fn from(_: AllocError) -> Self { RetriveError::AllocError }
}

#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct LinkedListItem<T> {
	pub data: T,
	pub next: Option<NonNull<Self>>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaggedFrameArenaBlock {
	tag: NonMax<usize>,
	next: Option<Index<TaggedFrameArenaBlock>>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Tag<'a> {
	pub name: &'a str,
	raw: RawTag,
}

impl<'a> Tag<'a> {
	pub const DEFAULT_TAG_NAME: &'a str = "Unnamed";

	pub const fn new(raw: RawTag) -> Self {
		Self {
			name: Self::DEFAULT_TAG_NAME,
			raw,
		}
	}

	pub const fn with_name(self, name: &'a str) -> Self { Self { name, raw: self.raw } }

	pub const fn raw(&self) -> &RawTag { &self.raw }

	pub const fn into_raw(self) -> RawTag { self.raw }
}

impl AsRef<str> for Tag<'_> {
	#[inline(always)]
	fn as_ref(&self) -> &str { self.name }
}

impl AsRef<RawTag> for Tag<'_> {
	#[inline(always)]
	fn as_ref(&self) -> &RawTag { &self.raw }
}

impl Display for Tag<'_> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { write!(f, "{}", self.name) }
}

#[repr(transparent)]
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RawTag {
	index: NonMax<usize>,
}

impl RawTag {
	pub const fn new(tag: NonMax<usize>) -> Self { Self { index: tag } }

	pub const fn inner(&self) -> NonMax<usize> { self.index }

	pub const fn get(&self) -> usize { self.index.get() }
}

impl AsRef<Self> for RawTag {
	fn as_ref(&self) -> &Self { self }
}

// region: TaggedFrameAllocator

#[derive(Debug, Clone, Copy)]
pub struct TaggedFrameAllocatorDescriptor<'a, A: Allocator> {
	pub name: &'a str,
	pub valid_frames: u16,
	pub arena: &'a TaggedFrameHeap<A>,
}

pub struct TaggedFrameAllocator<'a, A: Allocator> {
	tag: Tag<'a>,

	current_block: RefCell<BorrowedBufferAllocator<'static>>,

	current_frame: u16,
	valid_frames: Option<NonZero<u16>>,

	arena: &'a TaggedFrameHeap<A>,
}

impl<'a, A: Allocator> TaggedFrameAllocator<'a, A> {
	pub fn new(desc: TaggedFrameAllocatorDescriptor<'a, A>) -> Self {
		// struct wb_MemoryInfo {
		// 	wb_usize totalMemory;
		//	wb_usize commitSize;
		// 	wb_usize pageSize;
		// 	wb_iflags commitFlags;
		// };
		//
		// struct wbi__TaggedHeapArena {
		// 	wb_isize tag;
		// 	wbi__TaggedHeapArena *next;
		// 	void *head,
		//	void *end;
		// 	char buffer;
		// };
		//
		// struct wb_TaggedHeap {
		// 	const char* name;
		// 	wb_MemoryPool pool;
		// 	wbi__TaggedHeapArena* arenas[WB_ALLOC_TAGGEDHEAP_MAX_TAG_COUNT];
		// 	wb_MemoryInfo info;
		// 	wb_usize arenaSize;
		//	wb_usize align;
		// 	wb_iflags flags;
		// };
		//
		// struct wb_TaggedHeapAllocator {
		// 	wb_TaggedHeap* heap;
		// 	wb_isize tag;
		// };

		// wb_TaggedHeap* wb_taggedBoostrap(wb_MemoryInfo info, wb_isize arenaSize, wb_flags flags);
		// void* wb_taggedAlloc(wb_TaggedHeap* heap, wb_isize tag, wb_usize size);
		// void wb_taggedFree(wb_TaggedHeap* heap, wb_isize tag);

		// wb_TaggedHeapAllocator* wb_taggedAllocInit(wb_TaggedHeap* heap, wb_isize tag);
		// void* wb_taggedAllocAlloc(wb_TaggedHeapAllocator* allocator, wb_usize size);
		// void wb_taggedAllocAdvance(wb_TaggedHeapAllocator* allocator);

		let TaggedFrameAllocatorDescriptor {
			valid_frames,
			arena,
			name,
		} = desc;

		Self {
			tag: arena.create_tag(),
			current_block: RefCell::new(BorrowedBufferAllocator::new(Storage::new(&mut []))),
			current_frame: 0,
			valid_frames: NonZero::new(valid_frames),
			arena,
			// category: Category::default(),
		}
	}

	#[inline(always)]
	pub const fn arena(&self) -> &'a TaggedFrameHeap<A> { self.arena }

	#[inline(always)]
	pub const fn valid_frames(&self) -> u16 {
		match self.valid_frames {
			Some(valid_frames) => valid_frames.get(),
			None => 0,
		}
	}

	pub fn advance(&mut self) {
		// NOTE: This must be called at the beginning or the comparison will be off by one
		self.current_frame += 1;

		let Some(frame_count) = self.valid_frames else {
			return;
		};

		if self.current_frame >= frame_count.get() {
			info!(target:"TaggedFrameAllocator::advance",  "Resetting frame allocator");

			unsafe { self.arena.deallocate(&self.tag) };

			self.current_frame = 0;
			*self.current_block.get_mut() = BorrowedBufferAllocator::new(Storage::new(&mut []));
		}
	}
}

unsafe impl<A: Allocator> Allocator for TaggedFrameAllocator<'_, A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		debug!(target: "TaggedFrameAllocator::allocate", "Allocating: {:?}", layout);

		let block_size = self.arena.block_layout.size();
		let blocks_needed = layout.size().div_ceil(block_size);

		if blocks_needed > self.arena.contiguous_blocks {
			return Err(error::oom());
		}

		let mut current_block = self.current_block.borrow_mut();
		// Try fast path allocation from the current block
		match current_block.allocate(layout) {
			Ok(current_block) => Ok(current_block),
			Err(_) => {
				trace!(target: "TaggedFrameAllocator::allocate", "Slow path taken");
				// We are dealing either with:
				// - The first allocation after creation of the allocator or after a reset
				// - A large allocation that requires multiple blocks
				// - The current block is exhausted
				// So blocks from the arena need to be allocated
				let (blocks_layout, _) = layout.repeat(blocks_needed).map_err(|_| AllocError)?;
				*current_block = BorrowedBufferAllocator::new(Storage::from_slice_ptr(
					self.arena.allocate(&self.tag, blocks_layout)?,
				));
				current_block.allocate(layout)
			},
		}
	}

	/// TaggedFrameAllocator doesn't deallocate memory, this is just a no-op
	unsafe fn deallocate(&self, _ptr: NonNull<u8>, _layout: Layout) {}
}

// endregion: TaggedFrameAllocator

#[derive(Debug, Clone, Copy)]
struct TaggedBlocksPoolState {
	blocks_list: LinkedRawBlocks,
	cap: usize,
	len: usize,
}

// We can implement the pool in 3 different ways:
// 1. Using a linked list of contiguos blocks (with len depending on `GrowthStrategy`) that each embed a tag list and a bitset free list
// 2. Separate linked list for the blocks
pub struct TaggedBlocksPool<A: Allocator> {
	block_layout: Layout,
	contiguous_blocks: usize,

	// free_list: InlineFreeList<TaggedFrameArenaBlock>,
	linked_blocks_layout: LinkedRawBlocksLayout,

	// This acts as a LinkedList<[InlineFreeListEntry<[u8; block_size]>]>, where Block is basically `[u8; block_size]`
	// blocks_list: Unique<LinkedListItem<InlineFreeListEntry<TaggedFrameArenaBlock>>>,
	// blocks_list: Unique<LinkedListItem<TaggedFrameArenaBlock>>,
	state: TaggedBlocksPoolState,

	// bit_free_list: BitSetFreeList<BitSetFreeListFixed>, // This is a bitset that represents the free blocks in the pool
	// bit_free_list_raw: BitSetFreeListRawParts,
	alloc: A,
}

impl<A: Allocator> TaggedBlocksPool<A> {
	pub const DEFAULT_CONTIGUOUS_BLOCKS: usize = RawBitStorage::BITS as usize; // Number of blocks to allocate at once

	#[inline(always)]
	pub const fn new_in(block_layout: Layout, alloc: A) -> Self {
		Self::with_contiguous_blocks_in(block_layout, Self::DEFAULT_CONTIGUOUS_BLOCKS, alloc)
	}

	#[inline(always)]
	pub const fn with_contiguous_blocks_in(block_layout: Layout, contiguous_blocks: usize, alloc: A) -> Self {
		assert!(
			contiguous_blocks % RawBitStorage::BITS as usize == 0,
			"contiguous_blocks must be a power of two"
		);

		assert!(
			layout_repeat(&block_layout, contiguous_blocks).is_ok(),
			"Desired number of blocks is too large"
		);

		Self {
			block_layout,
			contiguous_blocks,

			linked_blocks_layout: LinkedRawBlocksLayout::new(&block_layout, contiguous_blocks),

			state: TaggedBlocksPoolState {
				blocks_list: LinkedRawBlocks::EMPTY,
				cap: 0,
				len: 0,
			},

			// bit_free_list_raw: BitSetFreeList::<BitSetFreeListFixed, _>::new_in(&alloc).into_raw_parts().0, // This is a bitset that represents the free blocks in the pool
			alloc,
		}
	}

	// pub const fn len(&self) -> usize { self.len }

	pub fn grow(&mut self) -> Result<(), AllocError> { self.allocate_blocks() }

	pub fn reset(&mut self) {
		let len = self.state.len;
		for _ in 0..len {
			let head = self.state.blocks_list;
			let prev = head.prev(&self.linked_blocks_layout);
			let new_cap = self.state.cap - head.len();
			unsafe { self.alloc.deallocate(head.blocks().cast(), self.linked_blocks_layout.layout) };

			self.state = TaggedBlocksPoolState {
				blocks_list: prev.unwrap_or(LinkedRawBlocks::EMPTY),
				cap: new_cap,
				len: self.state.len - 1,
			};
		}
	}

	pub fn retrive(&mut self, tag: &RawTag) -> Result<NonNull<[u8]>, RetriveError> { self.retrive_contiguous(tag, 1) }

	pub fn retrive_contiguous(&mut self, tag: &RawTag, count: usize) -> Result<NonNull<[u8]>, RetriveError> {
		let count = NonZero::new(count).expect("Count must be greater than 0");

		if count.get() > self.contiguous_blocks {
			return Err(RetriveError::MaxBlocksExceeded); // Too many blocks requested
		}

		if self.state.len == 0 {
			self.allocate_blocks()?;
		}

		let mut i = 0;
		let mut current = Some(self.state.blocks_list);
		let block = loop {
			if i >= self.state.len {
				break None;
			}

			let Some(mut blocks) = current else { break None };

			if blocks.len() >= count.get() {
				// We know we have enough contiguous blocks but we need to check if enough blocks are free
				let mut free_list = ManuallyDrop::new(unsafe {
					BitVecFreeList::<_>::from_raw_parts(
						BitVecFreeListUnmanaged {
							// contiguous_slots_blocks: self.contiguous_blocks,
							ptr: Unique::from(blocks.raw.free_list),
							bit_capacity: blocks.len(),
							len: blocks.raw.free_list_len.read(),
						},
						&self.alloc,
					)
				});

				if let Some(range) = free_list.retrive_contiguous_variable(count) {
					debug!(target: "TaggedBlockPool::retrive_contiguous", "Found contiguous blocks in {:?} for {:?}", &range, tag);
					// self.len -= count.get();

					blocks.tags_mut()[range.clone()].fill(MaybeUninit::new(tag.inner()));

					break Some(NonNull::slice_from_raw_parts(
						unsafe { blocks.raw.blocks.add(range.start * self.block_layout.size()) },
						self.block_layout.size() * count.get(),
					));
				}
			}

			current = blocks.prev(&self.linked_blocks_layout);

			i += 1;
		};

		// There are two ways to handle this:
		// 1. We can allocate a new block of memory even if the current block is not full
		// 2. We can just return an Error saying we don't have enough space and let the caller handle it
		block.ok_or(RetriveError::NoMoreBlocks)
	}

	pub fn release(&mut self, tag: &RawTag) {
		debug!(target: "TaggedBlocksPool::release", "Current block count: {}", self.state.len);
		// 1. Traverse the linked list of blocks
		// 2. Check the free list for used blocks
		// 3. If used blocks are found, check if the blocks have the tag we are looking for
		// 4. If the tag is found, return the block to the free list
		// 5. Continue traversing the linked list until all blocks are checked
		let mut current = Some(self.state.blocks_list);
		for _ in 0..self.state.len {
			let Some(mut blocks) = current else { break };

			let mut free_list = BitVecFreeListUnmanaged {
				// contiguous_slots_blocks: self.contiguous_blocks,
				ptr: Unique::from(blocks.raw.free_list),
				bit_capacity: blocks.len(),
				len: unsafe { blocks.raw.free_list_len.read() },
			};

			// let mut released_slots = 0;
			for (slot_index, slot) in free_list.iter_mut().enumerate().filter(|(_, slot)| slot.any(SLOT_USED)) {
				let index = slot_index * RawBitStorage::BITS as usize;

				for bit_index in slot.iter_matches(SLOT_USED) {
					let slot_tag =
						unsafe { blocks.tags_mut().get_unchecked(index + (bit_index as usize)).assume_init() };

					if slot_tag == tag.inner() {
						debug!(target: "TaggedBlocksPool::release", "Slot {} released", index + (bit_index as usize));
						slot.set(bit_index, SLOT_FREE);
						// released_slots += 1;
					}
				}
			}

			// self.len += released_slots;

			current = blocks.prev(&self.linked_blocks_layout);
		}
	}

	// pub fn release_contigous(&mut self, tag: &BlockTag) {
	// 	// unsafe { self.ptr.as_mut().add(self.len).write(value) };
	// 	self.len += count;
	// }

	#[cold]
	fn allocate_blocks(&mut self) -> Result<(), AllocError> {
		let linked_blocks_layout = self.linked_blocks_layout;
		info!("Allocating new blocks: {:#?}", linked_blocks_layout);
		let ptr = self.alloc.allocate(linked_blocks_layout.layout)?.cast::<u8>();

		let link = unsafe {
			let mut link = LinkedRawBlocks::from_ptr(ptr, &linked_blocks_layout);
			link.set_prev(self.state.blocks_list.blocks());
			link.set_len(self.contiguous_blocks);
			link.raw.free_list_len.write(0);
			link.raw
				.free_list
				.cast::<u8>()
				.write_bytes(SLOT_FREE as u8, self.contiguous_blocks / RawBitStorage::SIZE);

			// We similar to Vec we only don't initialize the allocated memory we just initialize the free list since it is responsible for
			// managing the memory
			// link.raw.free_list_mut().fill(BitArray::EMPTY);

			// link.prev.write(match self.state.len == 0 {
			// true => None,
			// false => Some(self.state.blocks_list.blocks()),
			// });

			link
		};

		self.state = TaggedBlocksPoolState {
			blocks_list: link,
			cap: self.state.cap + self.contiguous_blocks,
			// self.state.len + self.contiguous_blocks;
			len: self.state.len + 1,
		};

		Ok(())
	}

	// fn bit_free_list_mut<'a>(raw: &'a mut BitVecFreeListUnmanaged, alloc: &'a A) -> BitVecFreeList<&'a A> {
	// 	unsafe { BitVecFreeList::from_raw_parts(*raw, alloc) }
	// }
}

impl<A: Allocator> Drop for TaggedBlocksPool<A> {
	fn drop(&mut self) {
		debug!("Dropping TaggedBlocksPool");
		self.reset();
	}
}

static EMPTY_RAW_BLOCKS_BLOCKS: &[u8; 0] = &[];
static EMPTY_RAW_BLOCKS_TAGS: &[MaybeUninit<NonMax<usize>>; 0] = &[];
static EMPTY_RAW_BLOCKS_FREE_LIST: &[BitStorage; 0] = &[];
static EMPTY_RAW_BLOCKS_LEN: usize = 0;

// static mut EMPTY_LINKED_RAW_BLOCKS_PREV: Option<NonNull<u8>> = None;
static EMPTY_LINKED_RAW_BLOCKS_PREV: EmptyLinkedRawBlocksPrev =
	EmptyLinkedRawBlocksPrev(unsafe { NonNull::new_unchecked(EMPTY_RAW_BLOCKS_BLOCKS.as_ptr().cast_mut()) });

const EMPTY_LINKED_RAW_BLOCKS: EmptyLinkedRawBlocks = EmptyLinkedRawBlocks(LinkedRawBlocks {
	raw: RawBlocks {
		blocks: unsafe { NonNull::new_unchecked(EMPTY_RAW_BLOCKS_BLOCKS.as_ptr().cast_mut()) },
		tags: unsafe { NonNull::new_unchecked(EMPTY_RAW_BLOCKS_TAGS.as_ptr().cast::<NonMax<usize>>().cast_mut()) },
		free_list: unsafe { NonNull::new_unchecked(EMPTY_RAW_BLOCKS_FREE_LIST.as_ptr().cast_mut()) },
		free_list_len: unsafe { NonNull::new_unchecked((&raw const EMPTY_RAW_BLOCKS_LEN).cast_mut()) },
		len: unsafe { NonNull::new_unchecked((&raw const EMPTY_RAW_BLOCKS_LEN).cast_mut()) },
	},
	prev: unsafe { NonNull::new_unchecked(ptr::from_ref(EMPTY_LINKED_RAW_BLOCKS_PREV.get_ref()).cast_mut()) },
});

/// A wrapper type for the canonical, statically allocated empty chunk.
///
/// For the canonical empty chunk to be `static`, its type must be `Sync`, which
/// is the purpose of this wrapper type. This is safe because the empty chunk is
/// immutable and never actually modified.
#[repr(transparent)]
struct EmptyLinkedRawBlocks(LinkedRawBlocks);

unsafe impl Sync for EmptyLinkedRawBlocks {}

impl EmptyLinkedRawBlocks {
	const fn get(&'static self) -> LinkedRawBlocks { self.0 }
}

#[repr(transparent)]
struct EmptyLinkedRawBlocksPrev(NonNull<u8>);

unsafe impl Sync for EmptyLinkedRawBlocksPrev {}

impl EmptyLinkedRawBlocksPrev {
	const fn get(&'static self) -> NonNull<u8> { self.0 }

	const fn get_ref(&'static self) -> &'static NonNull<u8> { &self.0 }
}

struct LinkedBlocks<'a> {
	pub blocks: &'a mut [u8],
	pub tags: &'a mut [MaybeUninit<NonMax<usize>>],
	pub free_list: &'a mut [BitStorage],
	pub len: &'a mut usize,
	pub prev: &'a mut NonNull<u8>,
}

#[derive(Copy, Clone)]
struct LinkedRawBlocks {
	raw: RawBlocks,
	// prev: NonNull<Option<NonNull<u8>>>,
	prev: NonNull<NonNull<u8>>,
}

impl LinkedRawBlocks {
	pub const EMPTY: Self = EMPTY_LINKED_RAW_BLOCKS.get();

	pub const fn dangling() -> Self {
		Self {
			raw: RawBlocks::dangling(),
			prev: NonNull::dangling(),
		}
	}

	pub fn is_empty(&self) -> bool { ptr::eq(self.blocks().as_ptr(), EMPTY_LINKED_RAW_BLOCKS.get().blocks().as_ptr()) }

	pub const fn len(&self) -> usize { self.raw.len() }

	pub fn set_len(&mut self, len: usize) { unsafe { self.raw.len.write(len) } }

	pub fn prev(&self, layout: &LinkedRawBlocksLayout) -> Option<LinkedRawBlocks> {
		match self.is_empty() {
			true => None,
			false => Some(unsafe { LinkedRawBlocks::from_ptr(self.prev.read(), layout) }),
		}
	}

	pub fn prev_raw(&self) -> Option<NonNull<u8>> {
		match self.is_empty() {
			true => None,
			false => Some(unsafe { self.prev.read() }),
		}
	}

	pub fn set_prev(&mut self, prev: NonNull<u8>) { unsafe { self.prev.write(prev) }; }

	pub const fn blocks(&self) -> NonNull<u8> { self.raw.blocks }

	// pub const fn blocks(&self, block_layout: &Layout) -> &[u8] {
	// 	unsafe {
	// 		NonNull::slice_from_raw_parts(
	// 			self.raw.blocks,
	// 			self.raw.len() * usize::max(block_layout.size(), block_layout.size()),
	// 		)
	// 		.as_ref()
	// 	}
	// }

	pub const fn tags(&self) -> &[MaybeUninit<NonMax<usize>>] { self.raw.tags() }

	pub fn tags_mut(&mut self) -> &mut [MaybeUninit<NonMax<usize>>] { self.raw.tags_mut() }

	pub unsafe fn from_ptr(ptr: NonNull<u8>, layout: &LinkedRawBlocksLayout) -> Self {
		Self {
			raw: unsafe { RawBlocks::from_ptr(ptr, &layout.raw_blocks_layout) },
			prev: unsafe { ptr.add(layout.prev_offset).cast::<NonNull<u8>>() },
		}
	}
}

impl Debug for LinkedRawBlocks {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("LinkedRawBlocks")
			.field("raw", &self.raw)
			.field("prev", &self.prev_raw())
			.finish()
	}
}

#[derive(Debug, Copy, Clone)]
pub struct LinkedRawBlocksLayout {
	raw_blocks_layout: RawBlocksLayout,
	layout: Layout,
	prev_offset: usize,
}

impl LinkedRawBlocksLayout {
	const fn new(block_layout: &Layout, contiguous_blocks: usize) -> Self {
		let raw_blocks_layout = RawBlocksLayout::new(block_layout, contiguous_blocks);
		let (layout, prev_offset) =
			try_unwrap!(raw_blocks_layout.layout.extend(Layout::new::<Option<NonNull<Self>>>()));

		Self {
			raw_blocks_layout,
			layout,
			prev_offset,
		}
	}
}

#[derive(Copy, Clone)]
struct RawBlocks {
	// [[u8; block_size]; len]
	pub blocks: NonNull<u8>,
	// [Tag; len]
	pub tags: NonNull<NonMax<usize>>,
	// [BitSetStorage; len / (BitSetStorage::BITS as usize)]
	pub free_list: NonNull<BitStorage>,
	// This is the number of used blocks in the pool
	pub free_list_len: NonNull<usize>,
	// same as `contiguous_blocks` or a multiple of it
	pub len: NonNull<usize>,
}

impl RawBlocks {
	pub const fn dangling() -> Self {
		Self {
			blocks: NonNull::dangling(),
			tags: NonNull::dangling(),
			free_list: NonNull::dangling(),
			free_list_len: NonNull::dangling(),
			len: NonNull::dangling(),
		}
	}

	pub unsafe fn from_ptr(ptr: NonNull<u8>, layout: &RawBlocksLayout) -> Self {
		Self {
			blocks: unsafe { ptr.add(layout.blocks_offset) },
			tags: unsafe { ptr.add(layout.tags_offset).cast::<NonMax<usize>>() },
			free_list: unsafe { ptr.add(layout.free_list_offset).cast::<BitStorage>() },
			free_list_len: unsafe { ptr.add(layout.free_list_len_offset).cast::<usize>() },
			len: unsafe { ptr.add(layout.len_offset).cast::<usize>() },
		}
	}

	pub const fn len(&self) -> usize { unsafe { self.len.read() } }

	pub const fn free_list_len(&self) -> usize { unsafe { self.free_list_len.read() } }

	pub const fn tags(&self) -> &[MaybeUninit<NonMax<usize>>] {
		unsafe { NonNull::slice_from_raw_parts(self.tags.cast(), self.len()).as_ref() }
	}

	pub fn tags_mut(&mut self) -> &mut [MaybeUninit<NonMax<usize>>] {
		unsafe { NonNull::slice_from_raw_parts(self.tags.cast(), self.len()).as_mut() }
	}
}

impl Debug for RawBlocks {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("RawBlocks")
			.field("blocks", &self.blocks)
			.field("tags", &self.tags())
			.field("free_list", &self.free_list)
			.field("free_list_len", &self.free_list_len())
			.field("len", &self.len())
			.finish()
	}
}

#[derive(Debug, Copy, Clone)]
struct RawBlocksLayout {
	layout: Layout,
	blocks_offset: usize,
	tags_offset: usize,
	free_list_offset: usize,
	free_list_len_offset: usize,
	len_offset: usize,
}

impl RawBlocksLayout {
	const fn new(block_layout: &Layout, contiguous_blocks: usize) -> Self {
		try_unwrap!(Self::try_new(block_layout, contiguous_blocks))
	}

	const fn try_new(block_layout: &Layout, contiguous_blocks: usize) -> Result<Self, LayoutError> {
		let (blocks_layout, _) = try_err!(layout_repeat(block_layout, contiguous_blocks));
		let tags_layout = try_err!(Layout::array::<NonMax<usize>>(contiguous_blocks));
		let free_list_layout = try_err!(Layout::array::<BitStorage>(
			contiguous_blocks / (RawBitStorage::BITS as usize)
		));

		// let layout = Layout::new::<Self>();
		// let (layout, offset_blocks) = try_err!(layout.extend(blocks_layout));
		let (layout, offset_blocks) = (blocks_layout, 0);
		let (layout, offset_tags) = try_err!(layout.extend(tags_layout));
		let (layout, offset_free_list) = try_err!(layout.extend(free_list_layout));
		let (layout, offset_free_list_len) = try_err!(layout.extend(Layout::new::<usize>()));
		let (layout, offset_len) = try_err!(layout.extend(Layout::new::<usize>()));

		Ok(Self {
			layout,
			blocks_offset: offset_blocks,
			tags_offset: offset_tags,
			free_list_offset: offset_free_list,
			free_list_len_offset: offset_free_list_len,
			len_offset: offset_len,
		})
	}
}

#[cfg(test)]
mod tests {
	use saga_core::ops::{BitAnd, Shr};

	use saga_core::defer;
	use saga_core::log::info;

	use super::*;
	use crate::{Allocator, Global, allocator::AllocatorExt, boxed::Box};

	struct Texture {
		pub data: [u8; 1024],
		pub size: usize,
		pub layout: Layout,
		pub tag: usize,
	}

	#[test]
	fn test_tagged_arena() {
		test_log::env_logger::builder()
			.filter(None, log::LevelFilter::Trace)
			.init();

		let arena = TaggedFrameHeap::new(unsafe {
			Layout::from_size_align_unchecked(DEFAULT_CPU_BLOCK_SIZE, Bytes::MiB(1).as_bytes())
		});

		let mut render_frame_allocator = TaggedFrameAllocator::new(TaggedFrameAllocatorDescriptor {
			name: "RenderFrameAllocator",
			valid_frames: 2,
			arena: &arena,
		});

		for i in 0..render_frame_allocator.valid_frames() {
			println!("");
			info!("Rendering frame {i}");

			{
				let texture = render_frame_allocator.allocate(Layout::new::<Texture>()).unwrap();
				defer!(unsafe { render_frame_allocator.deallocate(texture.cast(), Layout::new::<Texture>()) });

				// let boxed = render_frame_allocator.alloc_box([0u8; 1024]).unwrap();
				let boxed = Box::new_in([0u8; Bytes::KiB(10).as_bytes()], &render_frame_allocator);

				let texture_2 = Box::<Texture, _>::new_uninit_in(&render_frame_allocator);
			}

			render_frame_allocator.advance();
		}

		println!("");
		info!("Shutting down");
	}

	fn one<N: TryFrom<u8>>() -> N { 1u8.try_into().unwrap_or_else(|_| unreachable!()) }

	pub fn get_lsb<N>(n: N) -> N
	where
		N: BitAnd<Output = N> + TryFrom<u8>,
	{
		n & one()
	}

	pub fn get_msb<N>(n: N) -> N
	where
		N: Shr<usize, Output = N> + BitAnd<Output = N> + TryFrom<u8>,
	{
		let shift = core::mem::size_of::<N>() * 8 - 1;
		(n >> shift) & one()
	}

	#[test]
	fn test_bit_storage() {
		// test_log::env_logger::builder()
		// 	.filter(None, log::LevelFilter::Trace)
		// 	.init();

		let mut storage = BitStorage::EMPTY;

		storage.set(0, true);
		assert_eq!(storage.get(0), true);

		println!("Array: {:?}", storage);
		println!("MSB: {}", get_msb(storage.bits()));
		println!("LSB: {}", get_lsb(storage.bits()));

		storage.set(2, true);
		assert_eq!(storage.get(2), true);

		storage.set(3, false);
		assert_eq!(storage.get(3), false);

		storage.set_range(4..=7, true);
		assert_eq!(storage.get(4), true);
		assert_eq!(storage.get(5), true);
		assert_eq!(storage.get(6), true);
		assert_eq!(storage.get(7), true);

		storage.set_range(..=3, false);
		assert_eq!(storage.get(1), false);
		assert_eq!(storage.get(2), false);
		assert_eq!(storage.get(3), false);

		let mut iter = storage.iter_ones();
		assert_eq!(iter.next(), Some(4));
		assert_eq!(iter.next(), Some(5));
		assert_eq!(iter.next(), Some(6));
		assert_eq!(iter.next(), Some(7));
		assert_eq!(iter.next(), None);

		for zero_index in storage.iter_zeros() {
			assert!(zero_index != 4);
			assert!(zero_index != 5);
			assert!(zero_index != 6);
			assert!(zero_index != 7);
		}

		storage.set_range(63..64, true);
		assert_eq!(storage.get(63), true);

		assert_eq!(storage.into_bool_array(), {
			let mut arr = [false; BitStorage::CAPACITY as usize];
			arr[4..=7].fill(true);
			arr[63] = true;
			arr
		});

		storage.set_range(.., true);
		assert_eq!(storage, BitStorage::FULLY_USED);
		storage.set_range(.., false);
		assert_eq!(storage, BitStorage::EMPTY);
		storage.set_range(..=63, true);
		assert_eq!(storage, BitStorage::FULLY_USED);
		storage.set_range(..=63, false);
		assert_eq!(storage, BitStorage::EMPTY);
	}
}
