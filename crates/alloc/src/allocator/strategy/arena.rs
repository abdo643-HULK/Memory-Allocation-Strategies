use saga_core::{
	alloc::Layout,
	cell::{Cell, Ref, RefCell, RefMut},
	mem::size_of,
	num::{NonZero, NonZeroUsize},
	ptr::{self, NonNull},
};

use saga_core::{
	mem::{self, Alignment},
	ptr::non_null::{NonNullExt, SliceExt},
};
use saga_core::log::{debug, trace};

use crate::{
	AllocError,
	Allocator,
	Global,
	Resettable,
	SizedTypeProperties,
	allocator::{
		Managed,
		ResetHint,
		ResizeOp,
		error,
		policies::{self, Growth},
	},
	collections::singly_linked_list::{Link, Pointer, SinglyLinkedList},
};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ArenaDescriptor<GS = policies::ExponentialGrowth, A = Global> {
	pub growth_strategy: GS,
	pub allocator: A,
	pub capacity: Option<NonZero<usize>>,
}

#[doc(alias("Linear", "Bump"))]
#[derive(Debug)]
pub struct Arena<GS = policies::ExponentialGrowth, A: Allocator = Global> {
	state: State,
	growth_strategy: GS,
	alloc: A,
	// alloc: AffixAllocator<A, BucketNode>,
}

static_assertions::assert_impl_all!(Arena: Allocator, Send);
static_assertions::assert_not_impl_all!(Arena: Sync);

// region: Constructors/Destructors

impl<GS> Arena<GS, Global> {
	#[inline]
	#[must_use]
	pub const fn new(growth_strategy: GS) -> Self { Self::new_in(growth_strategy, Global) }

	#[inline]
	#[must_use]
	pub fn with_capacity(growth_strategy: GS, capacity: usize) -> Self
	where
		GS: Growth,
	{
		Self::try_with_capacity_in(growth_strategy, capacity, Global).unwrap()
	}

	#[inline]
	pub fn try_with_capacity(growth_strategy: GS, capacity: usize) -> Result<Self, AllocError>
	where
		GS: Growth,
	{
		Self::try_with_capacity_in(growth_strategy, capacity, Global)
	}
}

impl<GS, A: Allocator> Arena<GS, A> {
	#[must_use]
	#[inline(always)]
	pub const fn new_in(growth_strategy: GS, alloc: A) -> Self {
		Self {
			state: State::new(),
			alloc,
			growth_strategy,
		}
	}
}

impl<GS: Growth, A: Allocator> Arena<GS, A> {
	pub fn with_capacity_in(growth_strategy: GS, capacity: usize, alloc: A) -> Self {
		Self::try_with_capacity_in(growth_strategy, capacity, alloc).unwrap()
	}

	pub fn try_with_capacity_in(growth_strategy: GS, capacity: usize, alloc: A) -> Result<Self, AllocError> {
		if capacity == 0 {
			return Ok(Self::new_in(growth_strategy, alloc));
		}

		let me = Self::new_in(growth_strategy, alloc);
		me.state.push_to_list(create_node(&me.alloc, 0, capacity, false, |cap, req| {
			me.growth_strategy.next_size(cap, req)
		})?);
		me.state.offset.set(0);

		Ok(me)
	}
}

impl<GS, A: Allocator> Drop for Arena<GS, A> {
	// NOTE: Not sure if I also need to call `self.state.reset()`
	#[inline(always)]
	fn drop(&mut self) {
		trace!("Dropping all buckets");
		self.state.bucket_list_mut().deinit();
	}
}

// endregion: Constructors/Destructors

impl<GS, A: Allocator> Arena<GS, A> {
	pub const fn offset(&self) -> usize { self.state.offset() }

	/// Returns the remaining space in the current bucket
	#[inline(always)]
	pub fn remaining(&self) -> usize {
		match self.state.bucket_list.borrow().head() {
			Some(node) => unsafe { node.as_ref() }.block_capacity() - (self.state.offset()),
			None => 0,
		}
	}

	pub fn buckets(&self) -> usize { self.state.bucket_list.borrow().iter().count() }

	/// Queries the current memory use of this arena.
	/// This will **not** include the storage required for internal keeping.
	#[inline]
	pub fn capacity(&self) -> usize {
		// Compute the actually allocated size excluding the
		// linked list node.
		self.state.bucket_list().iter().fold(0, |acc, node| acc + node.block_capacity())
	}

	/// The current implementation of this function is O(n).
	/// This is because we have to iterate over all nodes in the list.
	/// So use this function with caution ie. only in debug builds for example.
	pub fn owns(&self, ptr: NonNull<u8>) -> bool {
		for bucket in self.state.bucket_list().iter() {
			let bucket = NonNull::slice_from_raw_parts(NonNull::from(bucket).cast::<u8>(), bucket.capacity);

			if bucket.contains(ptr) {
				return true;
			}
		}

		false
	}

	pub fn bucket_addr(&self, ptr: NonNull<u8>) -> Option<NonZeroUsize> {
		for bucket in self.state.bucket_list().iter() {
			let node_start = NonNull::from(bucket).cast::<u8>();
			let node_end = unsafe { node_start.byte_add(bucket.block_capacity()) };

			if node_start <= ptr && ptr < node_end {
				return Some(NonNull::from(bucket).addr());
			}
		}

		None
	}

	/// Same as `reset_with_mode(ResetMode::RetainCapacity)`.
	#[inline(always)]
	pub fn reset(&mut self) -> Result<(), AllocError> { self.reset_with_mode(ResetHint::RetainCapacity) }

	/// Resets the arena to its initial state.
	/// This will deallocate all memory that has been allocated so far.
	///
	/// # Safety
	/// This function is only safe to call if the following conditions hold:
	///  
	/// - If all allocated memory is no longer in use.
	pub fn reset_with_mode(&mut self, mode: ResetHint) -> Result<(), AllocError> {
		let requested_capacity = match mode {
			ResetHint::Release => 0,
			ResetHint::RetainCapacity => self.capacity(),
			ResetHint::RetainWithCapacity(limit) => limit.get().min(self.capacity()),
		};

		trace!(target: "Arena::reset_with_mode", "requested capacity: {requested_capacity}");

		if requested_capacity == 0 {
			self.state.bucket_list_mut().deinit();
			self.state.reset();
			return Ok(());
		}

		let maybe_first_node = loop {
			let node = self.state.bucket_list_mut().pop();
			let Some(node) = node.map(|mut n| unsafe { n.as_mut() }) else {
				break None;
			};

			if node.pointer.has_next() {
				break Some(node);
			}

			unsafe { self.alloc.deallocate(node.as_non_null().cast(), node.layout()) };
		};

		trace!(target: "Arena::reset_with_mode", "maybe_first_node: {:?}", maybe_first_node);

		debug_assert!(maybe_first_node.is_none() || !(maybe_first_node.as_ref().unwrap().pointer.has_next()));

		*self.state.offset.get_mut() = 0;

		let total_size = requested_capacity + BucketNode::SIZE;

		let Some(first_bucket) = maybe_first_node else {
			// if we don't have any nodes, just return
			return Ok(());
		};

		self.state.push_to_list(first_bucket.as_non_null());

		if first_bucket.capacity == total_size {
			return Ok(());
		}

		let node = unsafe {
			self.alloc
				.reallocate(
					first_bucket.as_non_null().cast::<u8>(),
					Layout::from_size_align_unchecked(first_bucket.capacity, BucketNode::ALIGNMENT.as_usize()),
					Layout::from_size_align_unchecked(total_size, BucketNode::ALIGNMENT.as_usize()),
				)?
				.cast::<BucketNode>()
		};
		unsafe { node.write(BucketNode::new(total_size)) };
		self.state.push_to_list(node);

		Ok(())
	}
}

impl<GS, A: Allocator> Arena<GS, A> {
	#[inline]
	fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError>
	where
		GS: Growth,
	{
		let mut current_node = match self.state.list_head() {
			Some(head) => head,
			None => self.create_node(0, layout.size() + layout.align(), zeroed, |cap, req| {
				self.growth_strategy.next_size(cap, req)
			})?,
		};

		// Try to allocate in the current node first, if that fails, try to grow it in place or create a new one
		// Instead of a while loop with a break, we use a for loop with a fixed number of iterations to avoid potential infinite loops
		// The maximum number of iterations is 2: one for the current node and one for a new node if needed
		for _ in 0..=1 {
			let node = unsafe { current_node.as_mut() };
			let cursor = unsafe { node.block_non_null().byte_add(self.state.offset()) };
			let aligned_cursor =
				unsafe { NonNullExt::align_up(cursor, Alignment::from_layout(&layout)).unwrap_unchecked() };
			let offset = self.state.offset() + unsafe { aligned_cursor.offset_from_unsigned(cursor) };
			let new_offset = offset + layout.size();

			if new_offset <= node.block_capacity() {
				self.state.offset.set(new_offset);

				return Ok(NonNull::slice_from_raw_parts(
					unsafe { node.block_non_null().byte_add(offset) },
					layout.size(),
				));
			}

			let new_capacity = unsafe { NonZero::new_unchecked(BucketNode::SIZE + new_offset) };
			match unsafe { self.alloc.grow_in_place(node.as_non_null().cast(), node.layout(), new_capacity) } {
				Ok(_) => node.capacity = new_capacity.get(),
				Err(_) => {
					current_node = self.create_node(
						node.block_capacity(),
						layout.size() + layout.align(),
						zeroed,
						|cap, req| self.growth_strategy.next_size(cap, req),
					)?
				},
			};
		}

		Err(AllocError)
	}

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let Some(mut head) = self.state.list_head() else {
			return;
		};

		let cursor = unsafe { head.as_mut().block_non_null().add(self.state.offset()) };
		let end = unsafe { ptr.add(layout.size()) };

		if cursor == end {
			self.state.offset.set(self.state.offset() - layout.size());
		}
	}

	#[inline]
	unsafe fn resize<const ZEROED: bool>(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		let old_size = layout.size();
		let new_size = new_size.get();

		let mut node = self.state.list_head().ok_or(AllocError)?;
		let node = unsafe { node.as_mut() };

		let cursor = unsafe { node.block_non_null().add(self.state.offset()) };
		let ptr_end = unsafe { ptr.add(old_size) };

		let offset = match ResizeOp::new(old_size, new_size) {
			None => return Ok(()),
			Some(ResizeOp::Grow) => {
				if ptr_end != cursor {
					return Err(AllocError);
				}

				let additional_size = old_size - new_size;
				let remaining_space = node.block_capacity() - self.state.offset();

				if additional_size > remaining_space {
					return Err(AllocError);
				}

				if ZEROED {
					unsafe { ptr.byte_add(old_size).write_bytes(0, additional_size) };
				}

				self.state.offset() + additional_size
			},
			Some(ResizeOp::Shrink) => match ptr_end != cursor {
				true => return Ok(()),
				false => self.state.offset() + (old_size - new_size),
			},
		};

		self.state.offset.set(offset);

		Ok(())
	}

	fn create_node(
		&self,
		prev_len: usize,
		minimum_size: usize,
		zeroed: bool,
		growth_strategy: impl Fn(usize, usize) -> Option<NonZeroUsize>,
	) -> Result<NonNull<BucketNode>, AllocError> {
		let node = create_node(&self.alloc, prev_len, minimum_size, zeroed, growth_strategy)?;
		self.state.push_to_list(node);
		self.state.offset.set(0);
		Ok(node)
	}
}

unsafe impl<GS: Growth, A: Allocator> Allocator for Arena<GS, A> {
	#[inline(always)]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	#[inline(always)]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, true) }

	#[inline(always)]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.deallocate(ptr, layout) } }

	#[inline(always)]
	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.resize::<false>(ptr, layout, new_size) }
	}

	#[inline(always)]
	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize::<true>(ptr, layout, new_size) }
	}
}

unsafe impl<GS: Growth, A: Allocator> Managed for Arena<GS, A> {}

impl<GS: Growth, A: Allocator> Resettable for Arena<GS, A> {
	fn reset(&mut self, mode: ResetHint) -> Result<(), crate::allocator::Unsupported> {
		self.reset_with_mode(mode).unwrap();
		Ok(())
	}

	unsafe fn reset_unchecked(&self, mode: ResetHint) -> Result<(), crate::allocator::Unsupported> {
		let requested_capacity = match mode {
			ResetHint::Release => 0,
			ResetHint::RetainCapacity => self.capacity(),
			ResetHint::RetainWithCapacity(limit) => limit.get().min(self.capacity()),
		};

		if requested_capacity == 0 {
			self.state.bucket_list_borrow_mut().deinit();
			unsafe { self.state.reset_unchecked() };
			return Ok(());
		}

		let maybe_first_node = loop {
			let node = self.state.bucket_list_borrow_mut().pop();
			let Some(node) = node.map(|mut n| unsafe { n.as_mut() }) else {
				break None;
			};

			if node.pointer.has_next() {
				break Some(node);
			}

			unsafe { self.alloc.deallocate(node.as_non_null().cast(), node.layout()) };
		};

		debug_assert!(maybe_first_node.is_none() || !(maybe_first_node.as_ref().unwrap().pointer.has_next()));

		self.state.offset.set(0);

		let total_size = requested_capacity + BucketNode::SIZE;

		let Some(first_bucket) = maybe_first_node else {
			// if we don't have any nodes, just return
			return Ok(());
		};

		self.state.push_to_list(first_bucket.as_non_null());

		if first_bucket.capacity == total_size {
			return Ok(());
		}

		let node = unsafe {
			self.alloc
				.reallocate(
					first_bucket.as_non_null().cast::<u8>(),
					Layout::from_size_align_unchecked(first_bucket.capacity, BucketNode::ALIGNMENT.as_usize()),
					Layout::from_size_align_unchecked(total_size, BucketNode::ALIGNMENT.as_usize()),
				)
				.unwrap()
				.cast::<BucketNode>()
		};

		unsafe { node.write(BucketNode::new(total_size)) };
		self.state.push_to_list(node);

		Ok(())
	}
}

impl<GS: Default, A: Allocator + Default> Default for Arena<GS, A> {
	fn default() -> Self { Self::new_in(GS::default(), A::default()) }
}

fn create_node<A: Allocator>(
	alloc: &A,
	prev_len: usize,
	minimum_size: usize,
	zeroed: bool,
	growth_strategy: impl Fn(usize, usize) -> Option<NonZeroUsize>,
) -> Result<NonNull<BucketNode>, AllocError> {
	const BUCKET_NODE_OVERHEAD: usize = BucketNode::SIZE + 16;

	let required_size = minimum_size + BUCKET_NODE_OVERHEAD;
	let size = growth_strategy(prev_len, required_size).ok_or(AllocError)?.get();

	let layout = Layout::from_size_align(size, BucketNode::ALIGNMENT.as_usize())
		.map_err(|_| error::invalid_layout(error::LayoutError::InvalidSize(size)))?;

	let node_buffer = match zeroed {
		true => alloc.allocate_zeroed(layout),
		false => alloc.allocate(layout),
	}?;

	debug!("Allocated new bucket with layout: {:?}", layout);

	let new_node = node_buffer.cast::<BucketNode>();
	unsafe { new_node.write(BucketNode::new(node_buffer.len())) };

	Ok(new_node)
}

#[derive(Debug)]
struct State {
	bucket_list: RefCell<BucketList>,
	offset: Cell<usize>,
	previous_offset: Cell<usize>,
	zeroed: Cell<bool>,
}

impl State {
	#[inline(always)]
	pub const fn new() -> Self {
		Self {
			bucket_list: RefCell::new(SinglyLinkedList::new()),
			offset: Cell::new(0),
			previous_offset: Cell::new(0),
			zeroed: Cell::new(false),
		}
	}

	#[inline(always)]
	pub const fn offset(&self) -> usize { self.offset.get() }

	#[inline(always)]
	pub fn bucket_list(&self) -> Ref<'_, BucketList> { self.bucket_list.borrow() }

	#[inline(always)]
	pub fn bucket_list_borrow_mut(&self) -> RefMut<'_, BucketList> { self.bucket_list.borrow_mut() }

	#[inline(always)]
	pub fn bucket_list_mut(&mut self) -> &mut BucketList { self.bucket_list.get_mut() }

	#[inline(always)]
	pub fn list_head(&self) -> Option<NonNull<BucketNode>> { self.bucket_list.borrow().head() }

	#[inline(always)]
	pub fn push_to_list(&self, node: NonNull<BucketNode>) { self.bucket_list_borrow_mut().push(node); }

	#[inline(always)]
	pub fn reset(&mut self) { unsafe { self.reset_unchecked() } }

	#[inline(always)]
	pub unsafe fn reset_unchecked(&self) {
		self.bucket_list.replace(SinglyLinkedList::new());
		self.offset.replace(0);
		self.previous_offset.replace(0);
		self.zeroed.replace(false);
	}
}

type BucketList = SinglyLinkedList<BucketNode, <BucketNode as Link>::Target>;

impl BucketList {
	fn deinit(&mut self) {
		while let Some(mut node) = self.pop() {
			let node = unsafe { node.as_mut() };
			unsafe { Global.deallocate(node.as_non_null().cast(), node.layout()) };
		}
	}
}

#[derive(Debug)]
struct BucketNode {
	pointer: Pointer<BucketNode>,
	pub capacity: usize,
}

impl BucketNode {
	#[inline(always)]
	pub const fn new(capacity: usize) -> Self {
		Self {
			pointer: Pointer::new(),
			capacity,
		}
	}

	#[allow(dead_code)]
	#[inline(always)]
	pub fn as_mut_ptr(&mut self) -> *mut u8 { ptr::from_mut(self).cast() }

	#[inline(always)]
	pub fn as_non_null(&mut self) -> NonNull<Self> { NonNull::from(self) }

	#[inline(always)]
	pub const fn block_capacity(&self) -> usize { self.capacity - size_of::<Self>() }

	#[inline(always)]
	pub fn block_mut_ptr(&mut self) -> *mut u8 { unsafe { ptr::from_mut(self).cast::<u8>().add(size_of::<Self>()) } }

	#[inline(always)]
	pub fn block_non_null(&mut self) -> NonNull<u8> { unsafe { NonNull::new_unchecked(self.block_mut_ptr()) } }

	#[inline(always)]
	pub const fn layout(&self) -> Layout {
		unsafe { Layout::from_size_align_unchecked(self.capacity, Self::ALIGNMENT.as_usize()) }
	}

	// pub fn buffer(this: NonNull<Self>) -> NonNull<[u8]> {
	// 	unsafe {
	// 		NonNull::slice_from_raw_parts(
	// 			NonNull::new_unchecked(this.cast::<u8>().add(size_of::<Self>())),
	// 			this.as_ref().actual_buffer_len(),
	// 		)
	// 	}
	// }
}

unsafe impl Link for BucketNode {
	type Handle = NonNull<BucketNode>;
	type Target = BucketNode;

	fn as_raw(handle: &Self::Handle) -> NonNull<Self::Target> { *handle }

	unsafe fn from_raw(ptr: NonNull<Self::Target>) -> Self::Handle { ptr }

	unsafe fn pointer(target: NonNull<Self::Target>) -> NonNull<Pointer<Self::Target>> {
		NonNull::from(&unsafe { target.as_ref() }.pointer)
	}
}

#[cfg(test)]
mod tests {
	use rand::{Rng, SeedableRng, rngs::StdRng};
	use saga_core::mem::Bytes;

	use super::*;
	use crate::allocator::{AllocatorExt, policies::ExponentialGrowth};

	#[test]
	fn reset_with_capacity() {
		let mut arena_allocator = Arena::new(ExponentialGrowth);
		// provides some variance in the allocated data
		let mut random = StdRng::seed_from_u64(19930913);
		for _ in 0..25 {
			let _ = arena_allocator.reset();
			let mut alloced_bytes: usize = 0;
			let total_size: usize = random.random_range(256..=16384);
			while alloced_bytes < total_size {
				let size = random.random_range(16..=256);
				let alignment = Alignment::new(32).unwrap();
				let slice = Allocator::allocate(
					&arena_allocator,
					Layout::array::<u8>(size).unwrap().align_to(alignment.as_usize()).unwrap(),
				)
				.unwrap();
				assert!(mem::is_aligned_to(slice.addr().get(), alignment));
				assert!(slice.len() >= size);
				alloced_bytes += slice.len();
			}
		}

		arena_allocator.state.bucket_list().iter().for_each(|node| {
			println!("node capacity: {}", node.capacity);
		});
	}

	#[test]
	fn find_bug() {
		test_log::env_logger::init();

		let mut arena_allocator = Arena::new(ExponentialGrowth);
		// provides some variance in the allocated data
		let mut pow = 1;
		for iters in core::iter::repeat_with(|| {
			2usize.pow({
				pow += 1;
				pow
			})
		})
		.take_while(|&iters| iters <= Bytes::GiB(1).as_bytes())
		{
			println!("Running with iters: {}", iters);

			for _ in 0..iters {
				let _ = core::hint::black_box(Allocator::allocate(&arena_allocator, unsafe {
					Layout::from_size_align_unchecked(32, 8)
				}));
			}
		}
	}

	#[test]
	fn with_capacity() {
		let mut arena_allocator = Arena::try_with_capacity(ExponentialGrowth, Bytes::GiB(1).as_bytes()).unwrap();
		// provides some variance in the allocated data
		let mut random = StdRng::seed_from_u64(19930913);
		for _ in 0..25 {
			let _ = arena_allocator.reset();
			let mut alloced_bytes: usize = 0;
			let total_size: usize = random.random_range(256..=16384);
			while alloced_bytes < total_size {
				let size = random.random_range(16..=256);
				let alignment = Alignment::new(32).unwrap();
				let slice = Allocator::allocate(
					&arena_allocator,
					Layout::array::<u8>(size).unwrap().align_to(alignment.as_usize()).unwrap(),
				)
				.unwrap();
				assert!(mem::is_aligned_to(slice.addr().get(), alignment));
				assert!(slice.len() >= size);
				alloced_bytes += slice.len();
			}
		}
	}

	#[test]
	fn reset_while_retaining_a_buffer() {
		let mut arena_allocator = Arena::new(ExponentialGrowth);

		// Create two internal buffers
		let _ = arena_allocator.allocate_array::<u8>(1);
		let _ = arena_allocator.allocate_array::<u8>(1000);

		// Check that we have at least two buffers
		let head = arena_allocator.state.list_head().unwrap();
		assert!(unsafe { head.as_ref() }.pointer.has_next());

		// This retains the first allocated buffer
		assert!(
			arena_allocator
				.reset_with_mode(ResetHint::RetainWithCapacity(NonZeroUsize::new(1).unwrap()))
				.is_ok()
		);
	}

	// ============================================================================
	// Comprehensive tests using shared harness
	// ============================================================================

	use crate::allocator::testing;

	/// Test Arena allocator basic operations with shared harness.
	#[test]
	fn test_arena_basic_with_harness() {
		let alloc = Arena::new(ExponentialGrowth);
		testing::test_allocator_basic(&alloc);
	}

	/// Test Arena allocator alignment with shared harness.
	#[test]
	fn test_arena_alignment_with_harness() {
		let alloc = Arena::new(ExponentialGrowth);
		testing::test_allocator_alignment(&alloc);
	}

	/// Test Arena allocator zeroed allocation.
	#[test]
	fn test_arena_zeroed_with_harness() {
		let alloc = Arena::new(ExponentialGrowth);
		testing::test_allocator_zeroed(&alloc);
	}

	/// Test Arena allocator multiple concurrent allocations.
	#[test]
	fn test_arena_multiple_with_harness() {
		let alloc = Arena::new(ExponentialGrowth);
		testing::test_allocator_multiple(&alloc);
	}

	/// Test Arena allocator stress test.
	#[test]
	fn test_arena_stress_with_harness() {
		let alloc = Arena::new(ExponentialGrowth);
		testing::test_allocator_stress(&alloc, 500);
	}

	/// Test Arena allocator random sizes (Zig-style).
	#[test]
	fn test_arena_random_sizes_with_harness() {
		let alloc = Arena::new(ExponentialGrowth);
		testing::test_allocator_random_sizes(&alloc, 42, 100);
	}

	// ============================================================================
	// Arena-specific tests
	// ============================================================================

	/// Test arena allocator growth behavior.
	#[test]
	fn test_arena_growth() {
		let alloc = Arena::new(ExponentialGrowth);

		// Allocate increasing sizes to trigger growth
		let sizes = [64, 256, 1024, 4096, 16384];

		for size in sizes {
			let layout = Layout::from_size_align(size, 8).unwrap();
			let ptr = Allocator::allocate(&alloc, layout).unwrap();
			assert!(ptr.len() >= size);
		}
	}

	/// Test arena allocator ownership.
	#[test]
	fn test_arena_owns() {
		let alloc = Arena::new(ExponentialGrowth);

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr = Allocator::allocate(&alloc, layout).unwrap();

		// Arena should own allocated pointer
		assert!(alloc.owns(ptr.cast()));

		// Arena should not own stack pointer
		let stack_val: u64 = 42;
		let stack_ptr = core::ptr::NonNull::from(&stack_val).cast::<u8>();
		assert!(!alloc.owns(stack_ptr));
	}

	/// Test arena allocator reset.
	#[test]
	fn test_arena_reset() {
		let mut alloc = Arena::new(ExponentialGrowth);

		// Allocate some memory
		let layout = Layout::from_size_align(256, 8).unwrap();
		for _ in 0..10 {
			let _ = Allocator::allocate(&alloc, layout).unwrap();
		}

		// Reset
		alloc.reset().unwrap();

		// Should be able to allocate again
		let ptr = Allocator::allocate(&alloc, layout).unwrap();
		assert!(ptr.len() >= 256);
	}

	/// Test arena allocator with pre-allocated capacity.
	#[test]
	fn test_arena_with_initial_capacity() {
		let alloc = Arena::try_with_capacity(ExponentialGrowth, 8192).unwrap();

		// Allocate up to capacity
		let layout = Layout::from_size_align(1024, 8).unwrap();
		for _ in 0..8 {
			let ptr = Allocator::allocate(&alloc, layout).unwrap();
			assert!(ptr.len() >= 1024);
		}
	}

	/// Test arena allocator data preservation across allocations.
	#[test]
	fn test_arena_data_preservation() {
		let alloc = Arena::new(ExponentialGrowth);

		let layout = Layout::from_size_align(64, 8).unwrap();

		// Allocate and write data
		let ptr1 = Allocator::allocate(&alloc, layout).unwrap();
		unsafe {
			for i in 0..64 {
				ptr1.cast::<u8>().add(i).write(i as u8);
			}
		}

		// Allocate more memory
		let ptr2 = Allocator::allocate(&alloc, layout).unwrap();
		unsafe {
			for i in 0..64 {
				ptr2.cast::<u8>().add(i).write((i + 100) as u8);
			}
		}

		// Verify first allocation data is preserved
		unsafe {
			for i in 0..64 {
				assert_eq!(ptr1.cast::<u8>().add(i).read(), i as u8);
			}
		}
	}

	/// Test arena allocator with various alignments.
	#[test]
	fn test_arena_various_alignments() {
		let alloc = Arena::new(ExponentialGrowth);

		fn is_aligned(ptr: *const u8, align: usize) -> bool {
			ptr.addr() & (align - 1) == 0
		}

		let alignments = [1, 2, 4, 8, 16, 32, 64, 128];

		for &align in &alignments {
			let layout = Layout::from_size_align(64, align).unwrap();
			let ptr = Allocator::allocate(&alloc, layout).unwrap();
			assert!(
				is_aligned(ptr.as_ptr().cast::<u8>(), align),
				"Pointer not aligned to {}",
				align
			);
		}
	}

	/// Test arena allocator stress with interleaved operations.
	#[test]
	fn test_arena_stress_interleaved() {
		let alloc = Arena::new(ExponentialGrowth);

		testing::test_allocator_stress_interleaved(&alloc, 100);
	}

	/// Test arena allocator large allocation.
	#[test]
	fn test_arena_large_allocation() {
		let alloc = Arena::new(ExponentialGrowth);

		// Allocate a large block
		let layout = Layout::from_size_align(Bytes::MiB(1).as_bytes(), 8).unwrap();
		let ptr = Allocator::allocate(&alloc, layout).unwrap();
		assert!(ptr.len() >= Bytes::MiB(1).as_bytes());

		// Write to verify memory is valid
		unsafe {
			ptr.cast::<u8>().write_bytes(0xAB, 1024);
		}
	}

	/// Test arena allocator typed allocations.
	#[test]
	fn test_arena_typed_allocation() {
		let alloc = Arena::new(ExponentialGrowth);

		#[repr(C)]
		struct TestStruct {
			a: u64,
			b: u32,
			c: [u8; 16],
		}

		let layout = Layout::new::<TestStruct>();
		let ptr = Allocator::allocate(&alloc, layout).unwrap();

		unsafe {
			let test_ptr = ptr.as_ptr().cast::<TestStruct>() as *mut TestStruct;
			(*test_ptr).a = 0xDEADBEEF_CAFEBABE;
			(*test_ptr).b = 0x12345678;
			(*test_ptr).c = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];

			assert_eq!((*test_ptr).a, 0xDEADBEEF_CAFEBABE);
			assert_eq!((*test_ptr).b, 0x12345678);
		}
	}

	/// Test arena allocator many small allocations.
	#[test]
	fn test_arena_many_small_allocations() {
		let alloc = Arena::new(ExponentialGrowth);

		let layout = Layout::from_size_align(8, 8).unwrap();

		for i in 0..1000 {
			let ptr = Allocator::allocate(&alloc, layout)
				.expect(&format!("Failed at allocation {i}"));
			unsafe { ptr.cast::<u64>().write(i as u64) };
		}
	}

	/// Test arena allocator reset with retain capacity.
	#[test]
	fn test_arena_reset_retain_capacity() {
		let mut alloc = Arena::new(ExponentialGrowth);

		// Allocate to build up capacity
		let layout = Layout::from_size_align(1024, 8).unwrap();
		for _ in 0..10 {
			let _ = Allocator::allocate(&alloc, layout).unwrap();
		}

		// Reset with retain capacity
		alloc.reset_with_mode(ResetHint::RetainCapacity).unwrap();

		// Should be able to allocate again with retained capacity
		for _ in 0..10 {
			let ptr = Allocator::allocate(&alloc, layout).unwrap();
			assert!(ptr.len() >= 1024);
		}
	}
}
