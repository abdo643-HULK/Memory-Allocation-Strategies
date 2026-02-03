// Buddy Allocator Implementation
// Based on: http://bitsquid.blogspot.com/2015/08/allocation-adventures-3-buddy-allocator.html
//
// Key features from the blog:
// 1. Inlined metadata - stored at the beginning of the managed buffer
// 2. Supports non-power-of-2 capacity by marking initial blocks as allocated
// 3. Zero per-allocation overhead - leverages Layout parameter
// 4. Minimal metadata: 1 bit per block for split tracking

use saga_core::{
	alloc::Layout,
	cell::{Cell, UnsafeCell},
	fmt::{Display, write},
	iter::Map,
	marker::PhantomData,
	num::{self, NonZero},
	ops::{Bound, Deref, DerefMut, Range, RangeBounds, RangeInclusive},
	ptr::NonNull,
};

use saga_core::{
	cmp::{u32::min, usize},
	leap,
	leap_unwrap,
	mem::Alignment,
	ptr::non_null::{NonNullExt, SliceExt},
};

use crate::{
	AllocError,
	Allocator,
	Global,
	Owning,
	Resettable,
	SizedTypeProperties,
	allocator::{
		ResetHint,
		Unsupported,
		Usage,
		building_blocks::free_list::{self, FreeListUnmanaged, UNBOUNDED},
		error,
	},
	handle_alloc_error,
	log,
};

pub struct BuddyAllocator {}

pub enum Status {
	Allocated = 1,
	Free = 0,
}

const BLOCK_ALLOCATED: u8 = 1;
const BLOCK_FREE: u8 = 0;

const FREE: bool = false;
const ALLOCATED: bool = true;
const SPLIT: bool = true;

/// A buddy allocator that manages memory in power-of-2 sized blocks.
///
/// ## Key Features (from Bitsquid blog)
///
/// - **Inlined metadata**: Metadata is stored at the start of the managed buffer
/// - **Non-power-of-2 support**: Works with any buffer size by marking excess as allocated
/// - **Zero per-allocation overhead**: Uses Layout parameter from Allocator trait
/// - **Minimal metadata**: Only 1 bit per block to track splits
/// - **Fast coalescing**: O(1) buddy finding using XOR
///
/// ## Memory Layout
///
/// ```text
/// [Metadata bits...][Free space for allocations...]
/// ```
///
/// The metadata is stored in the first N blocks (marked as allocated) where N is
/// the number of blocks needed to store the split bits.
///
/// ## Binary Tree Organization
///
/// - Level 0: One block of `block_size * 2^(num_levels-1)`
/// - Level 1: Two blocks of `block_size * 2^(num_levels-2)`
/// - Level N: 2^N blocks of `block_size * 2^(num_levels-N-1)`
/// - Final level: 2^(num_levels-1) blocks of `block_size`
///
/// ## Non-Power-of-2 Handling
///
/// When buffer size isn't a power of 2, we round up to the next power of 2
/// and mark the excess blocks as allocated, preventing their use.
///
/// `MAX_LEVELS`: Maximum number of levels in the buddy allocator tree.
#[derive(Debug)]
pub struct BitmappedBuddyAllocator<
	A: Allocator = Global,
	const ALIGNMENT: usize = { usize::SIZE },
	const MAX_LEVELS: usize = 32,
> {
	/// Base address of the managed buffer (includes inline metadata)
	buffer: NonNull<[u8]>,
	/// Current bytes allocated (for Usage trait)
	len: Cell<usize>,

	free_list: UnsafeCell<BuddyFreeList<MAX_LEVELS>>,

	/// Parent allocator (only used if we allocated the buffer ourselves)
	parent: A,
}

static_assertions::assert_impl_all!(BitmappedBuddyAllocator: Send);
static_assertions::assert_not_impl_all!(BitmappedBuddyAllocator: Sync);

unsafe impl<A: Allocator + Send, const MAX_LEVELS: usize> Send for BitmappedBuddyAllocator<A, MAX_LEVELS> {}

impl BitmappedBuddyAllocator {
	pub fn new(capacity: usize, min_size: usize) -> Self { Self::new_in(capacity, min_size, Global) }

	/// Creates a buddy allocator with the global allocator as parent.
	///
	/// # Arguments
	///
	/// * `capacity` - Total buffer size (can be any size)
	/// * `block_size` - Minimum allocation size (must be power of 2)
	#[inline]
	pub fn try_new(capacity: usize, min_size: usize) -> Result<Self, AllocError> {
		Self::try_new_in(capacity, min_size, Global)
	}
}

impl<A: Allocator, const ALIGNMENT: usize, const MAX_LEVELS: usize> BitmappedBuddyAllocator<A, ALIGNMENT, MAX_LEVELS> {
	pub const MAX_LVL: usize = 0;
	pub const MIN_LVL: usize = MAX_LEVELS - 1;
	pub const MAX_LEVELS: usize = MAX_LEVELS;
	pub const ALIGNMENT: Alignment = Alignment::max(leap_unwrap!(Alignment::new(ALIGNMENT)), FreeBuddyBlock::ALIGNMENT);

	pub fn new_in(capacity: usize, min_size: usize, parent: A) -> Self {
		Self::try_new_in(capacity, min_size, parent)
			.unwrap_or_else(|_| handle_alloc_error(unsafe { Layout::from_size_align_unchecked(capacity, min_size) }))
	}

	/// Creates a new buddy allocator that owns its buffer.
	///
	/// # Arguments
	///
	/// * `capacity` - Total buffer size (can be any size, will round up internally)
	/// * `block_size` - Minimum block size (must be power of 2, >= 2 * pointer size)
	/// * `parent` - Parent allocator for buffer allocation
	pub fn try_new_in(capacity: usize, min_size: usize, parent: A) -> Result<Self, AllocError> {
		let buffer_layout = Layout::from_size_align(capacity, Self::ALIGNMENT.as_usize())
			.map_err(|_| error::invalid_layout(error::InvalidSize(capacity)))?;

		unsafe {
			Self::from_buffer_in(
				parent.allocate_zeroed(buffer_layout)?,
				// Ensure block size can hold a free list node
				min_size.max(FreeBuddyBlock::SIZE),
				parent,
			)
		}
	}

	/// Creates a buddy allocator from an existing buffer (doesn't own it).
	///
	/// # Safety
	///
	/// - `buffer` must be valid and properly aligned
	/// - `buffer` must remain valid for the allocator's lifetime
	/// - Buffer must be large enough for metadata + actual allocations
	pub unsafe fn from_buffer_in(buffer: NonNull<[u8]>, min_size: usize, parent: A) -> Result<Self, AllocError> {
		// Validate block size is power of 2
		if !min_size.is_power_of_two() {
			log::error!("BuddyAllocator: min_size must be power of 2");
			return Err(error::invalid_layout(error::InvalidSize(min_size)));
		}

		if min_size < FreeBuddyBlock::SIZE {
			return Err(error::custom(format_args!(
				"BuddyAllocator: min_size must be at least {}",
				FreeBuddyBlock::SIZE
			)));
		}

		if buffer.len() < min_size {
			return Err(error::custom(format_args!(
				"BuddyAllocator: capacity ({}) must be at least min_size ({})",
				buffer.len(),
				min_size
			)));
		}

		if !NonNullExt::is_aligned_to(buffer, Self::ALIGNMENT) {
			return Err(error::custom(format_args!(
				"BuddyAllocator: buffer not aligned to {}",
				Self::ALIGNMENT.as_usize()
			)));
		}

		let virtual_capacity = buffer.len().next_power_of_two();
		let num_levels = calc_levels(virtual_capacity, min_size);
		assert!(
			(num_levels as usize) <= MAX_LEVELS,
			"BuddyAllocator: too many levels for MAX_LEVELS (increase MAX_LEVELS or use larger min_size)",
		);

		Ok(unsafe { Self::from_buffer_in_unchecked(buffer, min_size, parent) })
	}

	pub unsafe fn from_buffer_in_unchecked(buffer: NonNull<[u8]>, min_size: usize, parent: A) -> Self {
		debug_assert!(min_size.is_power_of_two(), "min_size must be power of 2");
		debug_assert!(
			min_size >= FreeBuddyBlock::SIZE,
			"min_size too small for free list nodes"
		);
		debug_assert!(buffer.len() >= min_size, "buffer too small for min_size");
		debug_assert!(
			NonNullExt::is_aligned_to(buffer, Self::ALIGNMENT),
			"Buffer not aligned to Self::ALIGNMENT",
		);

		// Round up to power of 2 for tree math
		let virtual_capacity = buffer.len().next_power_of_two();
		let num_levels = calc_levels(virtual_capacity, min_size);
		debug_assert!((num_levels as usize) <= MAX_LEVELS, "too many levels for MAX_LEVELS");

		let mut allocator = Self {
			parent,
			buffer,
			len: Cell::new(0),
			free_list: UnsafeCell::new(BuddyFreeList::new_unchecked(num_levels, min_size)),
		};

		allocator.init();

		allocator
	}
}

const fn calc_levels(capacity: usize, min_size: usize) -> u8 {
	let num_blocks = capacity.div_ceil(min_size);
	let tree_blocks = num_blocks.next_power_of_two();
	tree_blocks.trailing_zeros() as u8 + 1
}

impl<A: Allocator, const ALIGNMENT: usize, const MAX_LEVELS: usize> Drop
	for BitmappedBuddyAllocator<A, ALIGNMENT, MAX_LEVELS>
{
	#[inline]
	fn drop(&mut self) {
		unsafe {
			self.parent.deallocate(
				self.buffer.cast::<u8>(),
				// Safety: Layout was used during allocation so it has to be valid here
				Layout::from_size_align_unchecked(self.buffer.len(), Self::ALIGNMENT.as_usize()),
			)
		}
	}
}

impl<A: Allocator, const ALIGNMENT: usize, const MAX_LEVELS: usize> BitmappedBuddyAllocator<A, ALIGNMENT, MAX_LEVELS> {
	#[inline(always)]
	pub const fn alignment(&self) -> Alignment { Self::ALIGNMENT }

	/// Calculate usable capacity (total capacity minus metadata overhead)
	#[inline(always)]
	pub const fn capacity(&self) -> usize { self.total_capacity() - self.bitmap_byte_size() }

	/// Calculate total capacity of the buffer
	#[inline(always)]
	pub const fn total_capacity(&self) -> usize { self.buffer.len() }

	/// Get the actual block size from the stored log2 value
	#[inline(always)]
	pub const fn min_size(&self) -> usize { unsafe { (*self.free_list.get()).min_size() } }

	#[inline(always)]
	pub const fn levels(&self) -> u8 { unsafe { (*self.free_list.get()).levels } }
}

impl<A: Allocator, const ALIGNMENT: usize, const MAX_LEVELS: usize> BitmappedBuddyAllocator<A, ALIGNMENT, MAX_LEVELS> {
	/// Get metadata pointer
	#[inline]
	const fn bitmap(&self) -> NonNull<BitSlice> {
		unsafe {
			core::mem::transmute(NonNull::slice_from_raw_parts(
				self.buffer.cast::<usize>(),
				self.bitmap_byte_size() * usize::SIZE,
			))
		}
	}

	#[inline(always)]
	const fn bitmap_byte_size(&self) -> usize {
		// let total_blocks = (1usize << self.num_levels() as usize) - 1;
		// total_blocks.div_ceil(8)
		let num_leaves = (self.virtual_capacity() / self.min_size()) - 1;
		num_leaves.div_ceil(8) // NOTE: Maybe use `>> 3` since dividing by 8 which is a power of 2 value
	}

	/// Calculate how many min-sized blocks are needed to cover the bitmap.
	#[inline(always)]
	const fn blocks_for_bitmap(&self) -> usize {
		self.bitmap_byte_size().div_ceil(self.min_size()) // NOTE: Maybe use `>>` instead of `div_ceil` since min_size is guaranteed power of 2
	}

	/// Virtual start address (may be before actual buffer for non-power-of-2 sizes)
	const fn virtual_buffer(&self) -> NonNull<[u8]> {
		let virtual_size = self.virtual_capacity();
		let phantom_size = virtual_size - self.total_capacity();

		NonNull::slice_from_raw_parts(
			// Safety: virtual_start is a valid address for tree math, freelists is valid
			unsafe { self.buffer.cast::<u8>().byte_sub(phantom_size) },
			virtual_size,
		)
	}

	#[inline(always)]
	const fn virtual_capacity(&self) -> usize { self.total_capacity().next_power_of_two() }

	/// Get the level needed for a given size
	#[doc(alias("size_to_level", "level_at_size"))]
	#[inline]
	const fn level_for_size(&self, size: usize) -> Option<Level> {
		match size > self.capacity() {
			true => None,
			false => Some(unsafe { (*self.free_list.get()).level_for_size(size) }),
		}
	}

	#[doc(alias("level_to_size", "size_at_level"))]
	#[inline]
	const fn size_for_level(&self, lvl: Level) -> usize { self.total_capacity() / (1 << lvl.0) }

	/// Get block size at a given level
	#[inline]
	const fn block_size_for(&self, level: Level) -> usize { level.block_size(self.levels(), self.min_size()) }

	// #[inline]
	// const fn index_of(&self, ptr: Option<NonNull<u8>>, level: Level) -> usize {
	// 	let offset = match ptr {
	// 		Some(ptr) => unsafe { ptr.byte_offset_from_unsigned(self.virtual_buffer()) },
	// 		None => 0,
	// 	};
	// 	let block_size = unsafe { (*self.free_list.get()).size_at_level(level) };

	// 	offset / block_size
	// }

	/// Convert a pointer to a block index at a given level.
	#[inline]
	const fn index_of(&self, ptr: NonNull<u8>, level: Level) -> usize {
		let offset = unsafe { ptr.byte_offset_from_unsigned(self.virtual_buffer()) };
		let block_size = unsafe { (*self.free_list.get()).size_at_level(level) };
		offset / block_size
	}

	/// Convert a block index at a given level to a pointer.
	#[inline]
	const fn index_to_ptr(&self, level: Level, level_index: usize) -> NonNull<[u8]> {
		let size = self.size_for_level(level);
		let offset = level_index * size;

		NonNull::slice_from_raw_parts(unsafe { self.virtual_buffer().cast::<u8>().add(offset) }, size)
	}

	/// Get global block ID for metadata (breadth-first numbering)
	#[inline(always)]
	const fn bitmap_index(&self, level: Level, level_index: usize) -> usize {
		// Level 0 has no bitmap entry (it's the root, no buddy)
		// Level 1: 1 pair at offset 0
		// Level 2: 2 pairs at offset 1
		// Level n: 2^(n-1) pairs at offset 2^(n-1) - 1
		debug_assert!(!level.is_root(), "level 0 has no bitmap entry");

		// (1 << level.as_usize()) + level_index - 1
		let offset = (1 << (level.as_usize() - 1)) - 1;
		offset + (level_index >> 1)
	}

	#[inline(always)]
	const fn buddy_index(block_index: usize) -> usize { block_index ^ 1 }
}

impl<A: Allocator, const ALIGNMENT: usize, const MAX_LEVELS: usize> BitmappedBuddyAllocator<A, ALIGNMENT, MAX_LEVELS> {
	/// Initialize the buddy allocator state after construction.
	///
	/// This marks metadata blocks as allocated and handles non-power-of-2 capacity.
	fn init(&mut self) {
		unsafe { self.bitmap().as_mut() }.clear();

		// Calculate how much space the bitmap needs
		let bitmap_byte_size = self.bitmap_byte_size();
		// Calculate how many leaf blocks are needed for the bitmap
		let bitmap_blocks = bitmap_byte_size.div_ceil(self.min_size());

		// Add entire virtual buffer as one block at level 0 (top level).
		let top_level = self.free_list.get_mut().root_level();

		// Virtual start address (may be before actual buffer)
		let virtual_buffer = self.virtual_buffer();
		self.free_list.get_mut().push(top_level, virtual_buffer);

		// Calculate how many min-sized blocks are "phantom" and allocate them first (outside real buffer).
		// These are at the beginning of the virtual space.
		match NonZero::new(self.virtual_capacity() - self.total_capacity()) {
			None => {
				// Power-of-2 buffer: add entire buffer as one block, then allocate bitmap
				self.free_list.get_mut().push(top_level, self.buffer);

				// Allocate blocks for the bitmap
				for _ in 0..bitmap_blocks {
					_ = self.allocate_from_level(
						unsafe { self.bitmap().as_mut() },
						self.level_for_size(self.min_size()).unwrap(),
					);
				}
			},
			Some(phantom_size) => {
				let min_size = self.min_size();
				let min_block_shift = min_size.trailing_zeros() as usize;

				// Real memory starts at this offset in virtual space
				let phantom_blocks = phantom_size.get() / self.min_size();

				// We need to add free blocks covering [phantom_size + bitmap_byte_size, virtual_size)
				// Blocks in [phantom_size, phantom_size + bitmap_byte_size) are reserved for bitmap.
				// Blocks in [0, phantom_size) are phantom (don't exist).
				let buffer_start = phantom_size.get() + bitmap_byte_size;
				let buffer = unsafe { self.buffer.cast::<u8>().byte_add(buffer_start) };

				let mut offset = buffer_start;
				while offset < self.virtual_capacity() {
					let remaining = self.virtual_capacity() - offset;

					let block_size = 1usize << (usize::BITS - 1 - remaining.leading_zeros());
					let block_size = block_size.max(min_size);

					let level = self.level_for_size(block_size).unwrap();

					let real_offset = offset - phantom_size.get();
					let block =
						NonNull::slice_from_raw_parts(unsafe { self.buffer.cast::<u8>().add(real_offset) }, block_size);

					self.free_list.get_mut().push(level, block);

					if !level.is_root() {
						let block_shift = block_size.trailing_zeros() as usize;
						// Mark bitmap for any buddy that's in phantom OR bitmap-reserved region
						let block_index = offset >> block_shift;
						// self.free_list.get_mut().offset_to_index(level, offset)
						let buddy_offset = Self::buddy_index(block_index) << block_shift;
						// If buddy is phantom OR in bitmap reserved region, mark it
						if buddy_offset < buffer_start {
							unsafe { self.bitmap().as_mut() }.set(self.bitmap_index(level, block_index), ALLOCATED);
						}
					}

					offset += block_size;
				}
			},
		}
	}

	unsafe fn init_unchecked(&self) {
		// Calculate how many leaf blocks are needed for metadata
		let metadata_blocks = self.bitmap_byte_size().div_ceil(self.min_size());

		// Mark metadata blocks as allocated (we do this by not adding them to free list)
		// Start adding free blocks after the metadata region
		let leaf_level = unsafe { (*self.free_list.get()).leaf_level() };

		let metadata = unsafe { self.bitmap().as_mut() };

		/* Initial the block levels */
		unsafe { (*self.free_list.get()).clear() };

		/* Initialize the clear the block index */
		// for (i = 0; i < (allocator->max_indexes + (BUDDY_NUM_BITS - 1)) / BUDDY_NUM_BITS; ++i)
		// 	allocator->block_index[i] = 0;
		metadata.clear();

		unsafe {
			(*self.free_list.get()).push_unchecked(
				Level::root(),
				NonNull::slice_from_raw_parts(self.buffer.cast::<u8>(), self.buffer.len()),
			)
		};
	}

	fn allocate_from_level(&self, freelist_bitmap: &mut BitSlice, target_level: Level) -> Option<NonNull<[u8]>> {
		// Try to get a free block, split if necessary
		// Find a free block at target_level or a larger block (higher up the tree)
		let (block_level, block_ptr) = {
			let mut block_level = (Level::root().to(target_level)).rev().peekable();
			loop {
				// Did we find a block? If not, we're out of memory
				if let Some(ptr) = unsafe { (*self.free_list.get()).pop(block_level.next()?) } {
					break Some((target_level, ptr));
				}
			}?
		};

		// Mark as allocated, level zero does not use a allocation flag
		if !block_level.is_root() {
			freelist_bitmap.toggle(self.bitmap_index(block_level, self.index_of(block_ptr, block_level)));
		}

		// Calculate the index of the block found
		// Do we need to split blocks?
		if block_level != target_level {
			self.split(freelist_bitmap, block_ptr, block_level, target_level);
		}

		Some(NonNull::slice_from_raw_parts(
			block_ptr,
			self.size_for_level(target_level),
		))
	}

	fn deallocate_from_level(&self, bitmap: &mut BitSlice, target_level: Level, block_ptr: NonNull<u8>) {
		let mut block_index = self.index_of(block_ptr, target_level);
		let mut block_ptr = NonNull::slice_from_raw_parts(block_ptr, self.size_for_level(target_level));
		let mut level = target_level;

		loop {
			// Flip the bit (level 0 has no bitmap entry - it's the root)
			let can_coalesce = match !level.is_root() {
				// If bit is now true, buddy is not free - can't coalesce
				// If bit is now false, both buddies are free - can coalesce
				true => !bitmap.toggle(self.bitmap_index(level, block_index)),
				// At level 0 (top), can't go higher
				false => false,
			};

			if !can_coalesce {
				break;
			}

			// Both buddies free - coalesce
			let buddy_index = Self::buddy_index(block_index);
			let buddy_ptr = self.index_to_ptr(level, buddy_index);
			unsafe { (*self.free_list.get()).remove(level, buddy_ptr.cast()) };

			// Move up to parent level (lower level number = larger block)
			let Some(parent_level) = level.parent() else {
				break;
			};

			// Parent block starts at the lower address
			if buddy_index < block_index {
				block_ptr = buddy_ptr;
			}

			block_index >>= 1; // Parent index equivalent to dividing by 2
			level = parent_level;
		}

		// Add the (possibly coalesced) block to its freelist
		unsafe { (*self.free_list.get()).push(level, block_ptr) };

		// Update usage tracking
		self.len.set(self.len.get().saturating_sub(self.block_size_for(level)));
	}

	/// Split a block at `level` into buddies down to `target_level`.
	fn split(&self, freelist_bitmap: &mut BitSlice, block_ptr: NonNull<u8>, block_level: Level, target_level: Level) {
		assert!(
			block_level < self.levels() && target_level < self.levels(),
			"levels out of range"
		);

		// Split the block until we reach the requested level
		for level in block_level.child().to(target_level) {
			let block_size = unsafe { (*self.free_list.get()).size_at_level(level) };

			// Buddy (right) goes to freelist
			let buddy = NonNull::slice_from_raw_parts(unsafe { block_ptr.add(block_size) }, block_size);
			unsafe { (*self.free_list.get()).push_unchecked(level, buddy) };

			// Flip bit for buddy (right) (it's free, left is being used/split further)
			freelist_bitmap.toggle(self.bitmap_index(level, self.index_of(buddy.cast(), level)));
		}
	}
}

unsafe impl<A: Allocator, const ALIGNMENT: usize, const MAX_LEVELS: usize> Allocator
	for BitmappedBuddyAllocator<A, ALIGNMENT, MAX_LEVELS>
{
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		// To find a free block we just take the first item from the list of blocks of that size, remove it from the list and return it.
		// If there is no block of the right size, we take the block of the next higher size and split that.
		// We use one of the two blocks we get and put the other one on the free list for that size.
		// If the list of blocks of the bigger size is also empty, we can go to the even bigger size, etc.
		// To make things easier for us, let's introduce the concept of levels.
		// We say that the single block that we start with, representing the entire buffer, is at level 0.
		// When we split that we get two blocks at level 1. Splitting them, we get to level 2, etc.
		// We can now write the pseudocode for allocating a block at level n:
		// if the list of free blocks at level n is empty
		//     allocate a block at level n-1 (using this algorithm)
		//     split the block into two blocks at level n
		//     insert the two blocks into the list of free blocks for level n
		// remove the first block from the list at level n and return it

		let Some(_) = NonZero::new(layout.size()) else {
			return Ok(NonNull::slice_from_raw_parts(NonNull::dangling(), 0));
		};

		// Account for alignment by increasing size if needed
		let layout = match layout.align() <= Self::ALIGNMENT.as_usize() {
			true => layout,
			false => layout.pad_to_align(),
		};

		let level = self.level_for_size(layout.size()).ok_or_else(|| {
			log::warn!(
				"BuddyAllocator: size {} exceeds capacity {}",
				layout.size(),
				self.capacity()
			);
			error::oom()
		})?;

		let block = self
			.allocate_from_level(
				unsafe { self.bitmap().as_mut() },
				level.parent().ok_or_else(error::oom)?,
			)
			.ok_or_else(error::oom)?;

		// Update usage tracking
		self.len.set(self.len.get() + block.len());

		let aligned_block = match layout.align() <= Self::ALIGNMENT.as_usize() {
			true => block,
			false => unsafe { block.byte_add(block.cast::<u8>().align_offset(layout.align())) },
		}
		.cast::<u8>();

		// Verify alignment
		debug_assert!(
			NonNullExt::is_aligned_to(block, Alignment::from_layout(&layout)),
			"Block not aligned"
		);

		Ok(NonNull::slice_from_raw_parts(aligned_block, layout.size()))
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		// The tricky part is the merging. Doing the merging is simple, we just take the two blocks,
		// remove them from the free list at level n and insert the merged block into the free list at level n-1.
		// The tricky part is to know when we should merge. I.e. when we are freeing a block p,
		// how do we know if it is buddy is also free, so that we can merge them?
		// First, note that we can easily compute the address of the buddy. Suppose we have free a block p at level n.
		// We can compute the index of that in the level as:
		// index_in_level_of(p,n) == (p - _buffer_start) / size_of_level(n)

		// If the index i is even, then the buddy as at index i+1 and otherwise the buddy is at i-1 and
		// we can use the formula above to solve for the pointer, given the index.
		// So given the address of the buddy, let's call it buddy_ptr, how can we know if it is free or not?
		// We could look through the free list for level n. If we find it there we know it is free and otherwise it's not.
		// But there could be thousands of blocks and walking the list is hard on the cache.
		// To do better, we need to store some kind of extra information.
		// We could use preambles and postambles as discussed earlier, but that would be a pity.
		// The buddy allocator has such nice, even block sizes: 1 K, 2 K, 4 K, we really don't want to mess that up with preambles and postambles.
		// But what we can do is to store a bit for each block, telling us if that block is free or allocated.
		// We can use the block index as described above to access this bitfield. This will require a total of (1 << num_level) bits.
		// Since the total size of the tree is (1 << num_levels) * leaf_size bytes, we can see that the overhead of
		// storing these extra bits is 1 / 8 / leaf_size.
		// With a decent leaf_size of say 128 (small allocations are better handled by a slab alloactor anyway) the overhead of this table is
		// just 0.1 %. Not too shabby.
		// But in fact we can do even better. We can get by with just half a bit per block. That sounds impossible, but here is how:
		// For each pair of buddies A and B we store the single bit is_A_free XOR is_B_free.
		// We can easily maintain the state of that bit by flipping it each time one of the buddies is freed or allocated.
		// When we consider making a merge we know that one of buddies is free, because it is only when a block has just been freed
		// that we consider a merge. This means we can find out the state of the other block from the XORed bit.
		// If it is 0, then both blocks are free. If it is 1 then it is just our block that is free.
		// So we can get by with just one bit for every pair of blocks, that's half a bit per block, or an overhead of just 1 / 16 / leaf_size.
		// At this point, careful readers may note that I have been cheating.
		// All this time I have assumed that we know the level n of the block that we are freeing.
		// Otherwise we cannot compute the address of the buddy or its index in the node tree.
		// But to know the level n of ptr we must know the size of its allocated block.
		// So this only really works if the user passes the size of the allocation when freeing the block.
		// I.e, the free(void *, size_t) interface that we discussed earlier.
		// If we want to support the simpler and more common API free(void *p), the alloator needs to somehow store the size of each alloation.
		// Again, using a preamble is possible, but we don't really want to.
		// We could use an array, indexed by (p - _buffer_start) / leaf_size to store the sizes. Note that this is not the same as the block index.
		// We can't use the block index, since we don't know the level.
		// Instead this is an index of size 1 << (num_levels - 1) with one entry for each possible pointer that the buddy allocator can return.
		// We don't have to store the full size (32 bits) in the index, just the level. That's 5 bits assuming that MAX_LEVELS = 32.
		// Since the number of entries in this index is half that of the block index this ammounts to 2.5 bits per block.
		// But we can do even better.
		// Instead of storing the size explicitly, we can use the block index and store a single bit to keep track of whether the block at that level has been split or not.
		// To find the level n of an allocated block we can use the algorithm:

		// n = num_levels - 1
		// while n > 0
		//     if block_has_been_split(ptr, n-1)
		//         return n
		//     n = n - 1
		// return 0

		// Since the leaf blocks can't be split, we only need 1 << (num_levels - 1) entries in the split index.
		// This means that the cost of the split index is the same as for the merge index, 0.5 bits per block.
		// It's a bit amazing that we can do all this with a total overhead of just 1 bit per block.
		// The prize of the memory savings is that we now have to loop a bit to find the allocated size.
		// But num_levels is usually small (in any case <= 32) and since we only have 1 bit per entry the cache usage is pretty good.
		// Furthermore, with this approach it is easy to offer both a free(void *) and a free(void *, size_t) interface.
		// The latter can be used by more sophisticated callers to avoid the loop to calculate the block size.

		let Some(size) = NonZero::new(layout.size()) else {
			return;
		};

		let layout = match layout.align() <= Self::ALIGNMENT.as_usize() {
			true => layout,
			false => layout.pad_to_align(),
		};

		let Some(level) = self.level_for_size(size.get()) else {
			log::error!("BuddyAllocator: invalid deallocation size {}", size);
			return;
		};
		let freelist_bitmap = unsafe { self.bitmap().as_mut() };

		self.deallocate_from_level(freelist_bitmap, level, ptr);

		let index = self.index_of(ptr, level);

		// // Add back to free list
		// unsafe { (*self.free_list.get()).push_unchecked(level, NonNull::slice_from_raw_parts(ptr, block_size)) };

		// // Try to coalesce with buddy
		// unsafe { (*self.free_list.get()).coalesce(self.buffer, freelist_bitmap, level, index) };
	}
}

impl<A: Allocator, const ALIGNMENT: usize, const MAX_LEVELS: usize> Resettable
	for BitmappedBuddyAllocator<A, ALIGNMENT, MAX_LEVELS>
{
	fn reset(&mut self, hint: ResetHint) -> Result<(), Unsupported> { unsafe { self.reset_unchecked(hint) } }

	unsafe fn reset_unchecked(&self, _hint: ResetHint) -> Result<(), Unsupported> {
		// Clear metadata
		unsafe { (*self.free_list.get()).clear() };
		unsafe { (*self.bitmap().as_ptr()).clear() };

		// Reset usage
		self.len.set(0);

		// Re-initialize
		self.init_unchecked();

		Ok(())
	}
}

impl<A: Allocator> Owning for BitmappedBuddyAllocator<A> {
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool {
		self.buffer.contains_slice(NonNull::slice_from_raw_parts(ptr, layout.size()))
	}
}

impl<A: Allocator> Usage for BitmappedBuddyAllocator<A> {
	#[inline]
	fn capacity(&self) -> usize { self.capacity() }

	#[inline]
	fn used(&self) -> usize { self.len.get() }

	#[inline]
	fn remaining(&self) -> usize { self.capacity().saturating_sub(self.len.get()) }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BuddyFreeList<const MAX_LEVELS: usize> {
	/// Free lists for each level [0..levels)
	/// Level 0 = largest blocks, final level = smallest (block_size)
	// free_lists: [FreeListUnmanaged<A, 0, UNBOUNDED>; MAX_LEVELS],
	lists: [BuddyLink; MAX_LEVELS],

	/// Number of tree levels (max 32, fits in u8)
	levels: u8,

	/// log2(min_size) - stores the exponent instead of the full value to save 7 bytes
	/// For example: 6 means 64 bytes (2^6), 10 means 1024 bytes (2^10)
	min_size_log2: u8,
}

impl<const MAX_LEVELS: usize> BuddyFreeList<MAX_LEVELS> {
	#[inline(always)]
	pub fn new(num_levels: u8, min_size: usize) -> Result<Self, AllocError> {
		if num_levels as usize > MAX_LEVELS {
			return Err(error::custom(format_args!("Too many levels in buddy allocator")));
		}

		Ok(Self::new_unchecked(num_levels, min_size))
	}

	pub const fn new_unchecked(num_levels: u8, min_size: usize) -> Self {
		const { assert!(MAX_LEVELS <= u8::MAX as usize, "MAX_LEVELS too large") };

		debug_assert!(num_levels as usize <= MAX_LEVELS, "num_levels exceeds MAX_LEVELS",);

		Self {
			lists: [None; MAX_LEVELS],
			levels: num_levels,
			min_size_log2: min_size.trailing_zeros() as u8,
		}
	}

	#[inline(always)]
	pub const fn min_size(&self) -> usize { 1 << self.min_size_log2 }
}

impl<const MAX_LEVELS: usize> BuddyFreeList<MAX_LEVELS> {
	#[inline(always)]
	pub const fn is_empty(&self, level: Level) -> bool { self.index(level).is_none() }

	#[doc(alias = "top_level")]
	#[inline(always)]
	pub const fn root_level(&self) -> Level { Level(0) }

	#[inline(always)]
	pub const fn leaf_level(&self) -> Level { Level(self.levels - 1) }

	#[inline(always)]
	pub fn clear(&mut self) {
		// Clear all free lists
		self.lists[..self.levels as usize].fill(None);
	}

	/// Take a block from the free list
	#[inline]
	pub fn pop(&mut self, level: Level) -> Option<NonNull<u8>> {
		let old_head = self.index_mut(level).take()?;
		let new_head = unsafe { (*old_head.as_ptr()).next };

		*self.index_mut(level) = new_head;

		if let Some(new_head) = new_head {
			unsafe { (*new_head.as_ptr()).prev = None };
		}

		Some(old_head.cast())
	}

	#[inline(always)]
	pub fn push(&mut self, level: Level, ptr: NonNull<[u8]>) {
		assert!(ptr.len() >= FreeBuddyBlock::SIZE, "Block too small for FreeBuddyBlock");
		assert!(
			NonNullExt::is_aligned_to(ptr, FreeBuddyBlock::ALIGNMENT),
			"Block not properly aligned for FreeBuddyBlock"
		);
		assert!(
			ptr.len() == level.block_size(self.levels, self.min_size()),
			"Block size does not match level block size"
		);
		assert!(
			level < self.levels,
			"Invalid level {} with max {}",
			level.0,
			self.levels - 1
		);

		unsafe { self.push_unchecked(level, ptr) };
	}

	/// Push a block to the front of the list.
	///
	/// # Safety
	/// - `ptr` must point to valid, aligned, writable memory of at least `size_of::<FreeBlock>()` bytes.
	/// - `ptr` must not already be in any freelist.
	pub unsafe fn push_unchecked(&mut self, level: Level, ptr: NonNull<[u8]>) {
		debug_assert!(ptr.len() >= FreeBuddyBlock::SIZE, "Block too small for FreeBuddyBlock");
		debug_assert!(
			NonNullExt::is_aligned_to(ptr, FreeBuddyBlock::ALIGNMENT),
			"Block not properly aligned for FreeBuddyBlock"
		);
		debug_assert!(
			ptr.len() == level.block_size(self.levels, self.min_size()),
			"Block size does not match level block size"
		);
		debug_assert!(
			level < self.levels,
			"Invalid level {} with max {}",
			level.0,
			self.levels - 1
		);

		let list = self.lists.get_unchecked_mut(level.0 as usize);
		let head = *list;

		// We are **not** using a circular list, so the new node's next is the current head of the list and prev is None
		let node = ptr.cast::<FreeBuddyBlock>();
		unsafe { node.write(FreeBuddyBlock { prev: None, next: head }) }

		if let Some(head) = head {
			unsafe { (*head.as_ptr()).prev = Some(node) };
		}

		*list = Some(node);
	}

	pub unsafe fn remove(&mut self, level: Level, node: NonNull<FreeBuddyBlock>) -> NonNull<[u8]> {
		match unsafe { ((*node.as_ptr()).prev.take(), (*node.as_ptr()).next.take()) } {
			// Middle
			(Some(prev), Some(next)) => unsafe {
				// Link prev <-> next => prev.next = next, next.prev = prev
				(*next.as_ptr()).prev = Some(prev);
				(*prev.as_ptr()).next = Some(next)
			},
			// End
			(Some(prev), None) => unsafe { (*prev.as_ptr()).next = None },
			// Start
			(None, Some(next)) => *self.index_mut(level) = Some(next),
			// Only node
			(None, None) => *self.index_mut(level) = None,
		}

		// TODO: Fix min size here
		NonNull::slice_from_raw_parts(node.cast::<u8>(), self.size_at_level(level)) // Size is unknown here
	}

	// pub fn remove(&self, layout: Layout) -> Result<NonNull<FreeNode>, AllocError> { todo!() }
	/// Remove a specific block from the free list
	pub fn pop_at(&mut self, level: Level, block: NonNull<u8>) -> Result<NonNull<FreeBuddyBlock>, AllocError> {
		let mut current = *self.index(level);
		// let mut prev: BuddyLink = None;

		while let Some(mut node_ptr) = current {
			if node_ptr.addr().get() == block.addr().get() {
				let node = unsafe { node_ptr.as_mut() };
				let next = node.next.take();
				match node.prev.take() {
					Some(prev_node) => unsafe { (*prev_node.as_ptr()).next = next },
					None => *self.index_mut(level) = next,
				}

				return Ok(node_ptr);
			}

			// prev = Some(node);
			current = unsafe { node_ptr.as_ref().next };
		}

		Err(AllocError)
	}

	pub fn coalesce(&mut self, buffer: NonNull<[u8]>, freelist_bitmap: &mut BitSlice, level: Level, index: usize) {
		let buddy_idx = self.buddy_index(index);

		// Check if buddy is free by trying to remove it from free list
		let buddy = unsafe { buffer.cast::<u8>().add(self.index_to_offset(level, buddy_idx)) };
		if self.pop_at(level, buddy).is_err() {
			return;
		}

		// Remove ourselves from free list too
		let block = unsafe { buffer.cast::<u8>().add(self.index_to_offset(level, index)) };
		self.pop_at(level, block);

		let Some(parent_level) = level.parent() else {
			// Can't coalesce at top level
			return;
		};

		// Merge into parent
		let parent_idx = index / 2;

		freelist_bitmap.set(self.size_at_level(parent_level), false);
		unsafe {
			self.push_unchecked(
				parent_level,
				NonNull::slice_from_raw_parts(
					buffer.cast::<u8>().add(self.index_to_offset(parent_level, parent_idx)),
					self.size_at_level(parent_level),
				),
			)
		};
		// self.push(buffer, freelist_bitmap, parent_level, parent_idx);

		// Recursively try to coalesce parent
		self.coalesce(buffer, freelist_bitmap, parent_level, parent_idx);
	}
}

impl<const MAX_LEVELS: usize> BuddyFreeList<MAX_LEVELS> {
	const fn free_count(&self, level: Level) -> usize {
		let mut count = 0;
		let mut current = *self.index(level);

		while let Some(node) = current {
			count += 1;
			current = unsafe { node.as_ref().next };
		}

		count
	}

	const fn index(&self, level: Level) -> &BuddyLink { self.get(level).unwrap() }

	const fn index_mut(&mut self, level: Level) -> &mut BuddyLink { self.get_mut(level).unwrap() }

	const fn get(&self, level: Level) -> Option<&BuddyLink> {
		// self.lists[level].get().map(|node| node.cast())

		// We create our own index/get because traits can't be used in const fn yet
		if level.0 as usize >= MAX_LEVELS {
			return None;
		}

		Some(unsafe { self.lists.as_ptr().add(level.0 as usize).as_ref().unwrap_unchecked() })
	}

	const fn get_mut(&mut self, level: Level) -> Option<&mut BuddyLink> {
		// We create our own index/get because traits can't be used in const fn yet
		if level.0 as usize >= MAX_LEVELS {
			return None;
		}

		Some(unsafe { self.lists.as_mut_ptr().add(level.0 as usize).as_mut().unwrap_unchecked() })
	}

	/// Get the level needed for a given size
	#[inline]
	const fn level_for_size(&self, size: usize) -> Level {
		// // Level 0 = largest, level (num_levels-1) = smallest
		// // size = min_block_size << (total_levels - 1 - level)
		// // level = total_levels - 1 - log2(size / min_block_size)
		// let size = size.max(self.min_size());
		// let rounded = size.next_power_of_two();
		// let needed_blocks = rounded >> self.min_size().trailing_zeros();

		let needed_blocks = size.div_ceil(self.min_size()).next_power_of_two();
		let shift = needed_blocks.trailing_zeros() as u8;
		Level((self.levels - 1) - shift)
	}

	/// Get block size at a given level
	#[inline]
	const fn size_at_level(&self, level: Level) -> usize { self.min_size() << (level.0 as usize) }

	/// Convert offset to block index at a given level
	#[inline]
	const fn offset_to_index(&self, level: Level, offset: usize) -> usize { offset / self.size_at_level(level) }

	/// Convert level and index to offset
	#[inline]
	const fn index_to_offset(&self, level: Level, level_index: usize) -> usize {
		level_index * self.size_at_level(level)
	}

	/// Get buddy index (sibling in binary tree)
	#[inline]
	const fn buddy_index(&self, index: usize) -> usize { index ^ 1 }
}

impl<const MAX_LEVELS: usize> Default for BuddyFreeList<MAX_LEVELS> {
	fn default() -> Self { Self::new(MAX_LEVELS as u8, FreeBuddyBlock::SIZE).unwrap() }
}

type BuddyLink = Option<NonNull<FreeBuddyBlock>>;

/// Intrusive free list node stored in free blocks
#[repr(C)]
struct FreeBuddyBlock {
	prev: BuddyLink,
	next: BuddyLink,
}

const _: () = {
	assert!(FreeBuddyBlock::SIZE <= (BuddyLink::SIZE * 2), "FreeNode too large");
};

pub struct Bit<'a> {
	bits: &'a usize,
	bit_pos: u8,
}

#[derive(Debug)]
#[repr(transparent)]
pub struct BitSlice {
	bits: [usize],
	// _bits: PhantomData<[usize]>,
	// _mem: [()],
}

impl BitSlice {
	const BITS: usize = usize::BITS as usize;
	const INDEX_SHIFT: usize = Self::BITS.trailing_zeros() as usize;
	const INDEX_MASK: usize = Self::BITS - 1;

	pub const fn new(bits: &[usize]) -> &Self { unsafe { core::mem::transmute(bits) } }

	pub const fn new_mut(bits: &mut [usize]) -> &mut Self { unsafe { core::mem::transmute(bits) } }
}

impl BitSlice {
	pub const fn is_set(&self, index: usize) -> bool {
		let word_index = index >> Self::INDEX_SHIFT;
		let bit_index = index & Self::INDEX_MASK;

		(self.bits[word_index] & (1 << bit_index)) != 0
	}

	pub fn set(&mut self, index: usize, value: bool) {
		let word_index = index >> Self::INDEX_SHIFT;
		let bit_index = index & Self::INDEX_MASK;

		let word = self.bits[word_index];

		self.bits[word_index] = match value {
			true => word | (1 << bit_index),
			false => word & !(1 << bit_index),
		};
	}

	pub fn toggle(&mut self, index: usize) -> bool {
		let word_index = index >> Self::INDEX_SHIFT;
		let bit_index = index & Self::INDEX_MASK;
		let mask = 1 << bit_index;

		let byte = self.bits[word_index];
		self.bits[word_index] ^= mask;
		(byte & mask) != 0
	}

	pub fn clear(&mut self) { self.bits.fill(0) }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Level(u8);

impl Level {
	#[inline]
	pub const fn root() -> Self { Self(0) }

	#[inline]
	pub const fn from_size(size: usize, levels: u8, min_size: usize) -> Self {
		let needed_blocks = size.div_ceil(min_size).next_power_of_two();
		Self(levels - 1 - (needed_blocks.trailing_zeros() as u8))
	}

	pub const fn as_usize(&self) -> usize { self.0 as usize }

	#[inline]
	pub const fn is_root(&self) -> bool { self.0 == 0 }

	#[inline]
	pub const fn parent(&self) -> Option<Self> { Some(Level(leap!(self.0.checked_sub(1)))) }

	#[inline]
	#[doc(alias("next"))]
	pub const fn child(&self) -> Self { Self(self.0 + 1) }

	#[inline]
	#[doc(alias("max_blocks"))]
	pub const fn block_count(&self) -> usize { 1 << self.0 }

	#[inline]
	pub const fn block_size(&self, levels: u8, min_size: usize) -> usize {
		min_size << (levels as usize - 1 - self.0 as usize)
	}

	#[inline]
	pub fn to(self, end_lvl: Level) -> impl ExactSizeIterator<Item = Level> + DoubleEndedIterator {
		RangeInclusive::new(self.0, end_lvl.0).map(Level)
	}
}

impl RangeBounds<Level> for Level {
	fn start_bound(&self) -> Bound<&Level> { Bound::Included(self) }

	fn end_bound(&self) -> Bound<&Level> { Bound::Excluded(self) }
}

impl PartialEq<u8> for Level {
	fn eq(&self, other: &u8) -> bool { self.0 == *other }
}

impl PartialOrd<u8> for Level {
	fn partial_cmp(&self, other: &u8) -> Option<core::cmp::Ordering> { self.0.partial_cmp(other) }
}

impl Display for Level {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { write!(f, "level {}", self.0) }
}

impl Deref for Level {
	type Target = u8;

	fn deref(&self) -> &Self::Target { &self.0 }
}

impl DerefMut for Level {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.0 }
}

impl IntoIterator for Level {
	type Item = Level;
	type IntoIter = Map<Range<u8>, fn(u8) -> Level>;

	fn into_iter(self) -> Self::IntoIter { (0..self.0).map(Level) }
}

impl<const SIZE: usize, T> core::ops::Index<Level> for [T; SIZE] {
	type Output = T;

	fn index(&self, index: Level) -> &Self::Output { &self[index.0 as usize] }
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn test_basic_allocations() {
		let allocator = BitmappedBuddyAllocator::try_new(1088, 64).unwrap();
		let total_blocks = (1usize << allocator.num_levels() as usize) - 1;
		let num_leaves = allocator.virtual_size() / allocator.min_size();
		assert_eq!((num_leaves - 1), total_blocks);

		println!("min size: {}", allocator.min_size());
		println!("num levels: {}", allocator.num_levels());
		println!("Allocator: {}", allocator.capacity());
		assert!(allocator.capacity() >= 1088);

		let layout1 = Layout::from_size_align(64, 8).unwrap();
		let ptr1 = allocator.allocate(layout1).unwrap();

		let layout2 = Layout::from_size_align(128, 8).unwrap();
		let ptr2 = allocator.allocate(layout2).unwrap();

		assert!(allocator.used() > 0);

		unsafe {
			allocator.deallocate(ptr1.cast(), layout1);
			allocator.deallocate(ptr2.cast(), layout2);
		}

		assert_eq!(allocator.used(), 0);
	}

	#[test]
	fn test_non_power_of_two_capacity() {
		// 1000 bytes is not a power of 2
		let allocator = BitmappedBuddyAllocator::try_new(1000, 64).unwrap();

		// Should still be able to allocate
		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr = allocator.allocate(layout).unwrap();

		unsafe {
			allocator.deallocate(ptr.cast(), layout);
		}
	}

	#[test]
	fn test_coalescing() {
		let allocator = BitmappedBuddyAllocator::try_new(1024, 64).unwrap();

		let layout = Layout::from_size_align(64, 8).unwrap();
		let mut ptrs = alloc::vec::Vec::new();

		for _ in 0..4 {
			ptrs.push(allocator.allocate(layout).unwrap());
		}

		for ptr in ptrs {
			unsafe { allocator.deallocate(ptr.cast(), layout) };
		}

		assert_eq!(allocator.used(), 0);

		// Should be able to allocate large block now
		let large = Layout::from_size_align(256, 8).unwrap();
		let ptr = allocator.allocate(large).unwrap();
		unsafe { allocator.deallocate(ptr.cast(), large) };
	}

	#[test]
	fn test_inline_metadata() {
		// Even with small capacity, metadata is inlined
		let allocator = BitmappedBuddyAllocator::try_new(512, 64).unwrap();

		// Metadata should be taking up some initial blocks
		// but we should still have usable space
		assert!(allocator.total_capacity() < 512);
		assert!(allocator.total_capacity() > 0);

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr = allocator.allocate(layout).unwrap();
		unsafe { allocator.deallocate(ptr.cast(), layout) };
	}

	#[test]
	fn test_alignment() {
		// For alignments > block_size, use block_size >= required alignment
		let allocator = BitmappedBuddyAllocator::try_new(4096, 256).unwrap();

		let layout = Layout::from_size_align(32, 256).unwrap();
		let ptr = allocator.allocate(layout).unwrap();

		assert_eq!(ptr.cast::<u8>().as_ptr() as usize % 256, 0);

		unsafe { allocator.deallocate(ptr.cast(), layout) };
	}

	#[test]
	fn test_reset() {
		let mut allocator = BitmappedBuddyAllocator::try_new(1024, 64).unwrap();

		let layout = Layout::from_size_align(128, 8).unwrap();
		let _ptr1 = allocator.allocate(layout).unwrap();
		let _ptr2 = allocator.allocate(layout).unwrap();

		assert!(allocator.used() > 0);

		allocator.reset(ResetHint::RetainCapacity).unwrap();
		assert_eq!(allocator.used(), 0);

		let large = Layout::from_size_align(256, 8).unwrap();
		let ptr = allocator.allocate(large).unwrap();
		unsafe { allocator.deallocate(ptr.cast(), large) };
	}

	// ============================================================================
	// Comprehensive tests using shared harness
	// ============================================================================

	use crate::allocator::testing;

	/// Test buddy allocator basic operations with shared harness.
	#[test]
	fn test_buddy_basic_with_harness() {
		let alloc = BitmappedBuddyAllocator::try_new(64 * 1024, 64).unwrap();
		testing::test_allocator_basic(&alloc);
	}

	/// Test buddy allocator zeroed allocation.
	#[test]
	fn test_buddy_zeroed_with_harness() {
		let alloc = BitmappedBuddyAllocator::try_new(32 * 1024, 64).unwrap();
		testing::test_allocator_zeroed(&alloc);
	}

	/// Test buddy allocator multiple concurrent allocations.
	#[test]
	fn test_buddy_multiple_with_harness() {
		let alloc = BitmappedBuddyAllocator::try_new(16 * 1024, 64).unwrap();
		testing::test_allocator_multiple(&alloc);
	}

	/// Test buddy allocator stress test.
	#[test]
	fn test_buddy_stress_with_harness() {
		let alloc = BitmappedBuddyAllocator::try_new(64 * 1024, 64).unwrap();
		testing::test_allocator_stress(&alloc, 100);
	}

	// ============================================================================
	// Buddy-specific tests
	// ============================================================================

	/// Test buddy allocator various block sizes.
	#[test]
	fn test_buddy_various_block_sizes() {
		let block_sizes = [32, 64, 128, 256];

		for block_size in block_sizes {
			let allocator = BitmappedBuddyAllocator::try_new(4096, block_size).unwrap();
			let layout = Layout::from_size_align(block_size, 8).unwrap();
			let ptr = allocator.allocate(layout).unwrap();
			assert!(ptr.len() >= block_size);
			unsafe { allocator.deallocate(ptr.cast(), layout) };
		}
	}

	/// Test buddy allocator exhaustion.
	#[test]
	fn test_buddy_exhaustion() {
		let allocator = BitmappedBuddyAllocator::try_new(512, 64).unwrap();

		let layout = Layout::from_size_align(64, 8).unwrap();
		let mut ptrs = alloc::vec::Vec::new();

		// Allocate until exhausted
		while let Ok(ptr) = allocator.allocate(layout) {
			ptrs.push(ptr);
			if ptrs.len() > 20 {
				break; // Safety limit
			}
		}

		assert!(!ptrs.is_empty(), "Should have allocated at least once");

		// Deallocate all
		for ptr in ptrs {
			unsafe { allocator.deallocate(ptr.cast(), layout) };
		}

		assert_eq!(allocator.used(), 0);
	}

	/// Test buddy allocator power of two sizes.
	#[test]
	fn test_buddy_power_of_two_allocations() {
		let allocator = BitmappedBuddyAllocator::try_new(8192, 64).unwrap();

		// Buddy allocators are efficient with power-of-two sizes
		let sizes = [64, 128, 256, 512, 1024];
		let mut ptrs = alloc::vec::Vec::new();

		for size in sizes {
			let layout = Layout::from_size_align(size, 8).unwrap();
			let ptr = allocator.allocate(layout).unwrap();
			assert!(ptr.len() >= size);
			ptrs.push((ptr, layout));
		}

		// Deallocate all
		for (ptr, layout) in ptrs {
			unsafe { allocator.deallocate(ptr.cast(), layout) };
		}
	}

	/// Test buddy allocator data preservation.
	#[test]
	fn test_buddy_data_preservation() {
		let allocator = BitmappedBuddyAllocator::try_new(4096, 64).unwrap();

		let layout = Layout::from_size_align(64, 8).unwrap();

		// Allocate and write data
		let ptr1 = allocator.allocate(layout).unwrap();
		unsafe {
			for i in 0..64 {
				ptr1.cast::<u8>().add(i).write(i as u8);
			}
		}

		// Allocate another block
		let ptr2 = allocator.allocate(layout).unwrap();
		unsafe {
			for i in 0..64 {
				ptr2.cast::<u8>().add(i).write((i + 100) as u8);
			}
		}

		// Verify first block data is preserved
		unsafe {
			for i in 0..64 {
				assert_eq!(ptr1.cast::<u8>().add(i).read(), i as u8);
			}
		}

		unsafe {
			allocator.deallocate(ptr2.cast(), layout);
			allocator.deallocate(ptr1.cast(), layout);
		}
	}

	/// Test buddy allocator stress with interleaved operations.
	#[test]
	fn test_buddy_stress_interleaved() {
		let allocator = BitmappedBuddyAllocator::try_new(32 * 1024, 64).unwrap();

		testing::test_allocator_stress_interleaved(&allocator, 50);
	}

	/// Test buddy allocator ownership.
	#[test]
	fn test_buddy_owns() {
		let allocator = BitmappedBuddyAllocator::try_new(4096, 64).unwrap();

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr = allocator.allocate(layout).unwrap();

		// Buddy should own allocated pointer
		assert!(allocator.owns(ptr.cast(), layout));

		// Buddy should not own stack pointer
		let stack_val: u64 = 42;
		let stack_ptr = core::ptr::NonNull::from(&stack_val).cast::<u8>();
		assert!(!allocator.owns(stack_ptr, Layout::new::<u64>()));

		unsafe { allocator.deallocate(ptr.cast(), layout) };
	}

	/// Test buddy allocator usage tracking.
	#[test]
	fn test_buddy_usage() {
		let allocator = BitmappedBuddyAllocator::try_new(4096, 64).unwrap();

		let initial_used = allocator.used();

		let layout = Layout::from_size_align(256, 8).unwrap();
		let ptr = allocator.allocate(layout).unwrap();

		assert!(allocator.used() > initial_used);

		unsafe { allocator.deallocate(ptr.cast(), layout) };

		assert_eq!(allocator.used(), initial_used);
	}

	/// Test buddy allocator capacity reporting.
	#[test]
	fn test_buddy_capacity() {
		let allocator = BitmappedBuddyAllocator::try_new(4096, 64).unwrap();

		// Capacity should be less than total due to metadata
		assert!(allocator.total_capacity() > 0);
		assert!(allocator.total_capacity() <= 4096);
	}

	/// Test buddy allocator large capacity.
	#[test]
	fn test_buddy_large_capacity() {
		let allocator = BitmappedBuddyAllocator::try_new(1024 * 1024, 128).unwrap();

		let layout = Layout::from_size_align(4096, 8).unwrap();
		let ptr = allocator.allocate(layout).unwrap();
		assert!(ptr.len() >= 4096);

		unsafe { allocator.deallocate(ptr.cast(), layout) };
	}
}
