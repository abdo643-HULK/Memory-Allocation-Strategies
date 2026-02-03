use saga_core::{alloc::Layout, cell::Cell, marker::PhantomData, mem::MaybeUninit, num::NonZero, ptr::NonNull};

use saga_core::cmp::usize;

use crate::{
	AllocError,
	Allocator,
	Resettable,
	SizedTypeProperties,
	allocator::{AllocResult, Arena, Global, Managed, ResetHint, Unsupported, error, policies},
	log,
};

// https://github.com/hexops/dawn/blob/main/src/dawn/native/PooledResourceMemoryAllocator.h
// https://github.com/hexops/dawn/blob/main/src/dawn/native/PooledResourceMemoryAllocator.cpp
// https://github.com/godotengine/godot/blob/master/core/os/pool_allocator.h
// https://github.com/godotengine/godot/blob/master/core/os/pool_allocator.cpp

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PoolDescriptor<A = Global, GS = policies::ExponentialGrowth> {
	/// The underlying allocator to use for allocating memory.
	pub allocator: A,
	/// The initial capacity of the pool.
	pub capacity: Option<NonZero<usize>>,
	/// The growth strategy of the pool.
	pub growth_strategy: GS,
	/// The options of the pool.
	pub zeroed: bool,
}

#[derive(Debug)]
pub struct TypedPoolAllocator<T, GS = policies::ExponentialGrowth, A: Allocator = Global> {
	pool: PoolAllocator<GS, A>,
	_marker: PhantomData<T>,
}

impl<T, GS: Unpin, A: Allocator + Unpin> Unpin for TypedPoolAllocator<T, GS, A> {}

impl<T, GS> TypedPoolAllocator<T, GS, Global> {
	// const ITEM_LAYOUT: Layout = unsafe {
	// 	Layout::from_size_align_unchecked(
	// 		mem::max(size_of::<T>(), size_of::<FreeNode>()),
	// 		mem::max(align_of::<T>(), align_of::<FreeNode>()),
	// 	)
	// };

	#[must_use]
	#[inline]
	pub fn new() -> Self
	where
		GS: Default,
	{
		Self::with_strategy_in(GS::default(), Global)
	}

	#[must_use]
	#[inline]
	pub const fn with_strategy(growth_strategy: GS) -> Self { Self::with_strategy_in(growth_strategy, Global) }

	#[inline]
	pub fn with_capacity(growth_strategy: GS, capacity: usize) -> Result<Self, AllocError>
	where
		GS: policies::Growth,
	{
		Self::with_capacity_in(growth_strategy, capacity, Global)
	}
}

impl<T, GS, A: Allocator> TypedPoolAllocator<T, GS, A> {
	pub fn new_in(alloc: A) -> Self
	where
		GS: Default,
	{
		Self::with_strategy_in(GS::default(), alloc)
	}

	pub const fn with_strategy_in(growth_strategy: GS, alloc: A) -> Self {
		Self {
			pool: PoolAllocator::of_in::<T>(growth_strategy, alloc),
			_marker: PhantomData,
		}
	}

	pub fn with_capacity_in(growth_strategy: GS, capacity: usize, alloc: A) -> Result<Self, AllocError>
	where
		GS: policies::Growth,
	{
		Ok(Self {
			pool: PoolAllocator::with_capacity_of_in::<T>(growth_strategy, capacity, alloc)?,
			_marker: PhantomData,
		})
	}
}

impl<T, GS: policies::Growth, A: Allocator> TypedPoolAllocator<T, GS, A> {
	pub fn reset(&mut self) -> Result<(), Unsupported> { self.pool.reset() }
}

impl<T, GS: Default, A: Allocator + Default> Default for TypedPoolAllocator<T, GS, A> {
	fn default() -> Self { Self::new_in(A::default()) }
}

unsafe impl<T, A: Allocator, GS: policies::Growth> Allocator for TypedPoolAllocator<T, GS, A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.pool.allocate::<false>(layout) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.pool.allocate_zeroed(layout) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.pool.deallocate(ptr, layout) } }

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.pool.reallocate(ptr, old_layout, new_layout) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.pool.reallocate_zeroed(ptr, old_layout, new_layout) }
	}

	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { Allocator::resize(&self.pool, ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { Allocator::resize_zeroed(&self.pool, ptr, layout, new_size) }
	}
}

saga_core::bitflags! {
	/// Flags for the pool allocator.
	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
	pub struct PoolAllocatorFlags: u32 {
		/// The allocator is growable.
		const GROWABLE = 0x1;
		/// The allocator is zeroed.
		const ZEROED = 0x2;
	}
}

#[derive(Debug)]
pub struct PoolAllocator<GS = policies::ExponentialGrowth, A: Allocator = Global> {
	// flags: PoolAllocatorFlags,
	block_layout: Layout,

	capacity: Cell<usize>,

	free_list: IntrusiveFreeList,
	free_list_len: Cell<usize>,

	arena: Arena<GS, A>,
}

static_assertions::assert_impl_all!(PoolAllocator: Send);
static_assertions::assert_not_impl_all!(PoolAllocator: Sync);

// Because the FreeList contains raw pointer it is not Send. But if the Allocator is Send, that means the pointers are stable and the PoolAllocator can be Send.
unsafe impl<GS: Send, A: Allocator + Send> Send for PoolAllocator<GS, A> {}

// region: Constructors/Destructors

impl<GS> PoolAllocator<GS, Global> {
	#[must_use]
	#[inline]
	pub const fn new(block_layout: Layout, growth_strategy: GS) -> Self {
		Self::new_in(block_layout, growth_strategy, Global)
	}

	#[must_use]
	#[inline]
	pub const fn of<T>(growth_strategy: GS) -> Self { Self::new_in(T::LAYOUT, growth_strategy, Global) }

	#[must_use]
	#[inline]
	pub const fn typed<T>(growth_strategy: GS) -> TypedPoolAllocator<T, GS, Global> {
		TypedPoolAllocator::with_strategy(growth_strategy)
	}
}

impl<GS> PoolAllocator<GS> {
	#[inline]
	pub fn try_with_capacity(block_layout: Layout, growth_strategy: GS, capacity: usize) -> Result<Self, AllocError>
	where
		GS: policies::Growth,
	{
		Self::try_with_capacity_in(block_layout, growth_strategy, capacity, Global)
	}
}

impl<GS, A: Allocator> PoolAllocator<GS, A> {
	// #[inline]
	// pub fn with_capacity(
	// 	block_layout: Layout,
	// 	growth_strategy: GS,
	// 	capacity: usize,
	// ) -> Result<PoolAllocator<GS, Global>, AllocError>
	// where
	// 	// A: Default,
	// 	GS: policies::Growth,
	// {
	// 	Self::with_capacity_in(block_layout, growth_strategy, capacity, Global::default())
	// }

	#[inline]
	pub fn with_capacity_of<T>(growth_strategy: GS, capacity: usize) -> Result<Self, AllocError>
	where
		A: Default,
		GS: policies::Growth,
	{
		Self::try_with_capacity_in(T::LAYOUT, growth_strategy, capacity, A::default())
	}

	#[inline]
	pub fn typed_with_capacity<T>(
		growth_strategy: GS,
		capacity: usize,
	) -> Result<TypedPoolAllocator<T, GS, A>, AllocError>
	where
		A: Default,
		GS: policies::Growth,
	{
		TypedPoolAllocator::with_capacity_in(growth_strategy, capacity, A::default())
	}

	#[inline]
	pub const fn new_in(block_layout: Layout, growth_strategy: GS, alloc: A) -> Self {
		Self {
			block_layout: calc_block_layout(block_layout),
			free_list: IntrusiveFreeList::new(),
			arena: Arena::new_in(growth_strategy, alloc),
			capacity: Cell::new(0),
			free_list_len: Cell::new(0),
		}
	}

	#[inline]
	pub fn try_with_capacity_in(
		block_layout: Layout,
		growth_strategy: GS,
		capacity: usize,
		alloc: A,
	) -> Result<Self, AllocError>
	where
		GS: policies::Growth,
	{
		let mut me = Self::new_in(block_layout, growth_strategy, alloc);
		me.reserve(capacity)?;
		Ok(me)
	}

	#[inline]
	pub const fn of_in<T>(growth_strategy: GS, alloc: A) -> Self { Self::new_in(T::LAYOUT, growth_strategy, alloc) }

	#[inline]
	pub fn with_capacity_of_in<T>(growth_strategy: GS, capacity: usize, alloc: A) -> Result<Self, AllocError>
	where
		GS: policies::Growth,
	{
		Self::try_with_capacity_in(T::LAYOUT, growth_strategy, capacity, alloc)
	}

	#[inline]
	pub const fn typed_in<T>(growth_strategy: GS, alloc: A) -> TypedPoolAllocator<T, GS, A> {
		TypedPoolAllocator::with_strategy_in(growth_strategy, alloc)
	}

	#[inline]
	pub fn typed_with_capacity_in<T>(
		growth_strategy: GS,
		capacity: usize,
		alloc: A,
	) -> Result<TypedPoolAllocator<T, GS, A>, AllocError>
	where
		GS: policies::Growth,
	{
		TypedPoolAllocator::with_capacity_in(growth_strategy, capacity, alloc)
	}
}

impl<GS, A: Allocator> Drop for PoolAllocator<GS, A> {
	#[inline]
	fn drop(&mut self) {
		//
		self.free_list.clear();
	}
}

// endregion: Constructors/Destructors

impl<GS: policies::Growth, A: Allocator> PoolAllocator<GS, A> {
	// We always allocate a chunk and `Allocator::allocate` is allowed to return blocks bigger than requested
	fn allocate<const ZEROED: bool>(&self, layout: Layout) -> AllocResult {
		if layout.size() > self.block_layout.size() {
			log::warn!(
				"Requested memory with size {}, while chunk size {}",
				layout.size(),
				self.block_layout.size()
			);
			return Err(AllocError);
		}

		if layout.align() > self.block_layout.align() {
			log::warn!(
				"Requested memory with alignment {}, while chunk alignment {}",
				layout.align(),
				self.block_layout.align()
			);
			return Err(AllocError);
		}

		match self.free_list.pop() {
			None => {
				let Ok(ptr) = (match ZEROED {
					true => Allocator::allocate_zeroed(&self.arena, self.block_layout),
					false => Allocator::allocate(&self.arena, self.block_layout),
				}) else {
					return Err(error::oom());
				};
				self.capacity.set(self.capacity.get() + 1);
				Ok(ptr)
			},
			Some(node) => {
				self.free_list_len.set(self.free_list_len.get() - 1);
				Ok(NonNull::slice_from_raw_parts(node, layout.size()))
			},
		}
	}

	/// The deallocation implementation doesn't actually need the layout,
	/// because the allocator always allocates a fixed-size block.
	/// But we use it to check if it *could* have been allocated by this allocator.
	///
	/// # Safety
	/// - `ptr` must be a valid pointer to a memory block allocated by this allocator.
	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		debug_assert!(self.owns(ptr), "Pointer is not owned by the allocator");

		if layout.size() > self.block_layout.size() {
			log::warn!(
				"Tried to deallocate memory with size {}, while chunk size {}",
				layout.size(),
				self.block_layout.size()
			);
			return;
		}

		self.free_list.add(ptr.cast::<FreeNode>());
		self.free_list_len.set(self.free_list_len.get() + 1);
	}

	unsafe fn resize<const ZEROED: bool>(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		debug_assert!(self.owns(ptr), "Pointer is not owned by the allocator");

		// Because there is no way to check the offset of a pointer that is aligned to a larger alignment,
		// we can only resize memory if the passed layout alignment is not larger than a block's alignment.
		if layout.align() > self.block_layout.align() {
			log::warn!(
				"Can't resize memory with alignment higher than the block alignment: {} > {}",
				layout.align(),
				self.block_layout.align()
			);
			return Err(AllocError);
		}

		match new_size.get() {
			size if size <= self.block_layout.size() => Ok(()),
			_ => {
				log::warn!(
					"Requested memory with size {}, while chunk size {}",
					new_size.get(),
					self.block_layout.size()
				);
				Err(AllocError)
			},
		}
	}
}

impl<GS: policies::Growth, A: Allocator> PoolAllocator<GS, A> {
	#[inline]
	pub fn owns(&self, ptr: NonNull<u8>) -> bool { self.arena.owns(ptr) }

	/// Preheats the memory pool by pre-allocating `size` items.
	/// This allows up to `size` active allocations before an
	/// `OutOfMemory` error might happen when calling `create()`.
	#[inline]
	pub fn reserve(&mut self, capacity: usize) -> Result<(), AllocError> {
		for _ in 0..capacity {
			self.free_list
				.add_mut(Allocator::allocate(&self.arena, self.block_layout)?.cast::<FreeNode>());
		}

		*self.capacity.get_mut() += capacity;
		*self.free_list_len.get_mut() += capacity;

		Ok(())
	}

	#[inline]
	pub fn reset(&mut self) -> Result<(), Unsupported> { Resettable::reset(self, ResetHint::RetainCapacity) }
}

unsafe impl<GS: policies::Growth, A: Allocator> Allocator for PoolAllocator<GS, A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate::<false>(layout) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate::<true>(layout) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.deallocate(ptr, layout) } }

	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize::<false>(ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize::<true>(ptr, layout, new_size) }
	}
}

unsafe impl<GS: policies::Growth, A: Allocator> Managed for PoolAllocator<GS, A> {}

impl<GS: policies::Growth, A: Allocator> Resettable for PoolAllocator<GS, A> {
	fn reset(&mut self, hint: ResetHint) -> Result<(), Unsupported> {
		self.arena.reset_with_mode(hint).unwrap();
		self.free_list.clear();
		Ok(())
	}

	unsafe fn reset_unchecked(&self, hint: ResetHint) -> Result<(), Unsupported> {
		unsafe { self.arena.reset_unchecked(hint) }?;
		self.free_list.clear();
		Ok(())
	}
}

const fn calc_block_layout(block_layout: Layout) -> Layout {
	unsafe {
		Layout::from_size_align_unchecked(
			usize::max(block_layout.size(), FreeNode::SIZE),
			usize::max(block_layout.align(), FreeNode::ALIGNMENT.as_usize()),
		)
	}
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct IntrusiveFreeList {
	head: Cell<Option<NonNull<FreeNode>>>,
}

// We can't implement Send and Sync for FreeList because it contains raw pointers and
// we can't guarantee that the memory is valid on another thread.
// The container using the FreeList has to deal with this.
static_assertions::assert_not_impl_all!(IntrusiveFreeList: Send, Sync);

impl IntrusiveFreeList {
	pub const fn new() -> Self { Self { head: Cell::new(None) } }

	pub fn add(&self, new_head: NonNull<FreeNode>) {
		let old_head = self.head.replace(Some(new_head));
		unsafe { new_head.write(FreeNode::new(old_head)) };
	}

	pub fn add_mut(&mut self, new_head: NonNull<FreeNode>) {
		let old_head = self.head.replace(Some(new_head));
		unsafe { new_head.write(FreeNode::new(old_head)) };
	}

	pub fn pop(&self) -> Option<NonNull<u8>> {
		let head = self.head.get()?;
		self.head.set(unsafe { head.as_ref().next() });
		Some(unsafe { NonNull::from(&head.as_ref().inner.data).cast() })
	}

	// This is safe because memory leaks are safe in Rust.
	pub fn clear(&self) { self.head.set(None); }
}

impl Drop for IntrusiveFreeList {
	#[inline]
	fn drop(&mut self) { self.clear() }
}

/// # Safety
///
/// FreeNode should only be used when you know that the memory is valid and the memory is not aliased.
/// Rust by default adds `noalias` to all mutable references, so we don't need to add it manually.
/// If you can't guarantee that the memory is not aliased, wrap it in a custom type with `PhantomPinned`.
#[derive(Clone, Copy)]
struct FreeNode {
	inner: FreeNodeInner,
}

impl FreeNode {
	#[inline(always)]
	pub const fn new(next: Option<NonNull<FreeNode>>) -> Self {
		Self {
			inner: FreeNodeInner { next },
		}
	}

	pub const fn next(&self) -> Option<NonNull<FreeNode>> { unsafe { self.inner.next } }
}

#[derive(Clone, Copy)]
union FreeNodeInner {
	/// The next free node in the list.
	next: Option<NonNull<FreeNode>>,
	/// The data of the node.
	data: [MaybeUninit<u8>; 0],
}

#[cfg(test)]
mod variants {
	#![allow(unused)]

	use saga_core::{alloc::Layout, cell::Cell, mem::replace, ptr::NonNull};

	use rand::seq::index;
	use saga_core::{mem, num::NonMax, ptr::non_null::SliceExt};

	use crate::{
		AllocError,
		Allocator,
		Vec,
		allocator::{AllocResult, BorrowedBufferAllocator, error, strategy::fixed::Storage},
		log,
	};

	use super::FreeNode;

	pub type StoragePoolAllocator<'a> = super::PoolAllocator<BorrowedBufferAllocator<'a>>;

	// https://docs.rs/object-pool/latest/object_pool/struct.Pool.html
	pub struct ObjectPool<T> {
		pool: Vec<ObjectPoolEntry<T>>,
		free_entries_head: Cell<Option<FreeListEntry>>,
	}

	impl<T> ObjectPool<T> {
		pub fn create(&mut self, value: T) -> usize {
			match self.free_entries_head.get() {
				None => {
					self.pool.push(ObjectPoolEntry::Occupied(value));
					self.pool.len() - 1
				},
				Some(FreeListEntry(index)) => {
					let index = index.get();
					let entry = &mut self.pool[index];

					match entry {
						ObjectPoolEntry::Free { next } => {
							self.free_entries_head.set(*next);
							*entry = ObjectPoolEntry::Occupied(value);
							index
						},
						ObjectPoolEntry::Occupied(_) => {
							unreachable!("free_entries_head points to an occupied entry")
						},
					}
				},
			}
		}

		pub fn free(&mut self, index: usize) {
			let Some(index) = NonMax::<usize>::new(index) else {
				log::warn!("Tried to free an invalid index: {}", index);
				return;
			};

			let entry = &mut self.pool[index.get()];
			let ObjectPoolEntry::Occupied(val) = entry else { return };

			core::mem::replace(
				entry,
				ObjectPoolEntry::Free {
					next: self.free_entries_head.get(),
				},
			);
			self.free_entries_head.set(Some(FreeListEntry(index)));
		}

		pub fn reset(&mut self) {
			self.pool.clear();
			self.free_entries_head.set(None);
		}
	}

	#[derive(Debug)]
	enum ObjectPoolEntry<T> {
		Free { next: Option<FreeListEntry> },
		Occupied(T),
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	struct FreeListEntry(NonMax<usize>);

	impl FreeListEntry {
		// Since an index can't exceed `isize::MAX`, we can use usize::MAX as a sentinel value.
		// pub const EMPTY: Self = Self(None);

		// pub const fn new() -> Self { Self::EMPTY }
	}

	// impl Default for FreeListEntry {
	// 	fn default() -> Self { Self::new() }
	// }
}

#[cfg(test)]
mod tests {
	use saga_core::mem::Bytes;

	use crate::{Vec, allocator::policies::ExponentialGrowth};

	use super::*;

	#[test]
	fn test_create() {
		test_log::env_logger::init();

		let mut pool = PoolAllocator::<_, Global>::try_with_capacity(
			Layout::from_size_align(Bytes::KiB(4).as_bytes(), 8).unwrap(),
			ExponentialGrowth,
			Bytes::MiB(16).as_bytes() / Bytes::KiB(4).as_bytes(),
		)
		.unwrap();

		assert_eq!(
			pool.capacity.get(),
			Bytes::MiB(16).as_bytes() / Bytes::KiB(4).as_bytes()
		);
		assert_eq!(pool.free_list_len.get(), pool.capacity.get());

		for _ in 0..(Bytes::MiB(16).as_bytes() / Bytes::KiB(4).as_bytes()) {
			let _ = Allocator::allocate(&pool, Layout::from_size_align(32, 8).unwrap()).unwrap();
		}

		assert_eq!(pool.free_list_len.get(), 0);

		Allocator::allocate(&pool, Layout::from_size_align(32, 8).unwrap()).unwrap();
		Allocator::allocate(&pool, Layout::from_size_align(32, 8).unwrap()).unwrap();
		Allocator::allocate(&pool, Layout::from_size_align(32, 8).unwrap()).unwrap();
		Allocator::allocate(&pool, Layout::from_size_align(32, 8).unwrap()).unwrap();

		assert_eq!(pool.free_list_len.get(), 0);
	}

	#[test]
	fn test_pool_allocator_growth_churn() {
		// Start with a small pool that is guaranteed to grow.
		let mut pool = PoolAllocator::<_>::try_with_capacity(Layout::new::<u64>(), ExponentialGrowth, 16).unwrap();
		let mut allocations = Vec::new();

		// 1. Allocate more items than the initial capacity to force growth.
		for _ in 0..32 {
			allocations.push(Allocator::allocate(&pool, Layout::new::<u64>()).unwrap());
		}

		// 2. Deallocate everything in a chaotic order to stress the free list.
		// For example, deallocate even-indexed items first, then odd-indexed.
		let mut evens = Vec::new();
		let mut odds = Vec::new();
		for (i, alloc) in allocations.drain(..).enumerate() {
			if i % 2 == 0 {
				evens.push(alloc);
			} else {
				odds.push(alloc);
			}
		}

		for alloc in evens {
			unsafe {
				pool.deallocate(alloc.cast(), Layout::new::<u64>());
			}
		}
		for alloc in odds {
			unsafe {
				pool.deallocate(alloc.cast(), Layout::new::<u64>());
			}
		}

		// 3. Re-allocate everything. If the free-list logic is buggy
		// after handling blocks from multiple buckets, this will hang.
		for _ in 0..32 {
			let _ = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();
		}
	}

	// ============================================================================
	// Pool allocator specific tests
	// ============================================================================

	/// Test that pool only allocates fixed-size blocks.
	#[test]
	fn test_pool_fixed_size_only() {
		let block_layout = Layout::from_size_align(64, 8).unwrap();
		let pool = PoolAllocator::new(block_layout, ExponentialGrowth);

		// Allocating smaller sizes should work (returns block_size)
		let small_layout = Layout::from_size_align(16, 8).unwrap();
		let ptr = Allocator::allocate(&pool, small_layout).unwrap();
		// The returned size should be at least what was requested
		assert!(ptr.len() >= small_layout.size());
		unsafe { Allocator::deallocate(&pool, ptr.cast(), small_layout) };

		// Allocating exact block size should work
		let ptr = Allocator::allocate(&pool, block_layout).unwrap();
		assert!(ptr.len() >= block_layout.size());
		unsafe { Allocator::deallocate(&pool, ptr.cast(), block_layout) };

		// Allocating larger than block size should fail
		let large_layout = Layout::from_size_align(128, 8).unwrap();
		assert!(Allocator::allocate(&pool, large_layout).is_err());
	}

	/// Test that pool rejects allocations with larger alignment than block alignment.
	#[test]
	fn test_pool_alignment_rejection() {
		let block_layout = Layout::from_size_align(64, 8).unwrap();
		let pool = PoolAllocator::new(block_layout, ExponentialGrowth);

		// Allocating with smaller alignment should work
		let small_align_layout = Layout::from_size_align(32, 4).unwrap();
		let ptr = Allocator::allocate(&pool, small_align_layout).unwrap();
		unsafe { Allocator::deallocate(&pool, ptr.cast(), small_align_layout) };

		// Allocating with same alignment should work
		let same_align_layout = Layout::from_size_align(32, 8).unwrap();
		let ptr = Allocator::allocate(&pool, same_align_layout).unwrap();
		unsafe { Allocator::deallocate(&pool, ptr.cast(), same_align_layout) };

		// Allocating with larger alignment should fail
		let large_align_layout = Layout::from_size_align(32, 64).unwrap();
		assert!(Allocator::allocate(&pool, large_align_layout).is_err());
	}

	/// Test that freed blocks are reused (LIFO order).
	#[test]
	fn test_pool_reuse_freed_blocks() {
		let pool = PoolAllocator::new(Layout::new::<u64>(), ExponentialGrowth);

		// Allocate three blocks
		let ptr1 = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();
		let ptr2 = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();
		let ptr3 = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();

		// Free in reverse order
		unsafe {
			Allocator::deallocate(&pool, ptr3.cast(), Layout::new::<u64>());
			Allocator::deallocate(&pool, ptr2.cast(), Layout::new::<u64>());
			Allocator::deallocate(&pool, ptr1.cast(), Layout::new::<u64>());
		}

		// Reallocate - should get same addresses in LIFO order
		let new_ptr1 = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();
		let new_ptr2 = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();
		let new_ptr3 = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();

		// LIFO: last freed (ptr1) should be first reallocated
		assert_eq!(new_ptr1.as_ptr() as *const u8, ptr1.as_ptr() as *const u8);
		assert_eq!(new_ptr2.as_ptr() as *const u8, ptr2.as_ptr() as *const u8);
		assert_eq!(new_ptr3.as_ptr() as *const u8, ptr3.as_ptr() as *const u8);
	}

	/// Test pool with pre-allocated capacity.
	#[test]
	fn test_pool_with_capacity() {
		let capacity = 100;
		let pool = PoolAllocator::try_with_capacity(Layout::new::<u64>(), ExponentialGrowth, capacity).unwrap();

		assert_eq!(pool.capacity.get(), capacity);
		assert_eq!(pool.free_list_len.get(), capacity);

		// Allocate all pre-allocated blocks
		let mut ptrs = Vec::new();
		for _ in 0..capacity {
			ptrs.push(Allocator::allocate(&pool, Layout::new::<u64>()).unwrap());
		}

		assert_eq!(pool.free_list_len.get(), 0);

		// Deallocate all
		for ptr in ptrs {
			unsafe { Allocator::deallocate(&pool, ptr.cast(), Layout::new::<u64>()) };
		}

		assert_eq!(pool.free_list_len.get(), capacity);
	}

	/// Test pool growth when capacity is exhausted.
	#[test]
	fn test_pool_growth() {
		let pool = PoolAllocator::new(Layout::new::<u64>(), ExponentialGrowth);

		assert_eq!(pool.capacity.get(), 0);

		// Allocate beyond initial capacity - should grow
		let mut ptrs = Vec::new();
		for _ in 0..50 {
			ptrs.push(Allocator::allocate(&pool, Layout::new::<u64>()).unwrap());
		}

		assert_eq!(pool.capacity.get(), 50);
		assert_eq!(pool.free_list_len.get(), 0);

		// Free all
		for ptr in ptrs {
			unsafe { Allocator::deallocate(&pool, ptr.cast(), Layout::new::<u64>()) };
		}

		assert_eq!(pool.free_list_len.get(), 50);
	}

	/// Test allocate_zeroed returns zeroed memory.
	#[test]
	fn test_pool_allocate_zeroed() {
		let pool = PoolAllocator::new(Layout::from_size_align(64, 8).unwrap(), ExponentialGrowth);

		let layout = Layout::from_size_align(64, 8).unwrap();
		let ptr = Allocator::allocate_zeroed(&pool, layout).unwrap();

		// Verify all bytes are zero
		let slice = unsafe { core::slice::from_raw_parts(ptr.as_ptr().cast::<u8>(), 64) };
		for (i, &byte) in slice.iter().enumerate() {
			assert_eq!(byte, 0, "Byte at offset {i} is not zero: {byte:#x}");
		}

		unsafe { Allocator::deallocate(&pool, ptr.cast(), layout) };
	}

	/// Test pool reset clears free list.
	#[test]
	fn test_pool_reset() {
		let mut pool = PoolAllocator::try_with_capacity(Layout::new::<u64>(), ExponentialGrowth, 10).unwrap();

		// Allocate some, free some
		let ptr1 = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();
		let ptr2 = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();
		unsafe { Allocator::deallocate(&pool, ptr1.cast(), Layout::new::<u64>()) };

		assert!(pool.free_list_len.get() > 0);

		// Reset
		pool.reset().unwrap();

		// Free list should be cleared (arena is reset)
		// After reset, allocating should work
		let ptr = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();
		unsafe { Allocator::deallocate(&pool, ptr.cast(), Layout::new::<u64>()) };
	}

	/// Test pool owns() method.
	#[test]
	fn test_pool_owns() {
		let pool = PoolAllocator::new(Layout::new::<u64>(), ExponentialGrowth);

		let ptr = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();

		// Pool should own allocated pointer
		assert!(pool.owns(ptr.cast()));

		// Pool should not own stack pointer
		let stack_val: u64 = 42;
		let stack_ptr = NonNull::from(&stack_val).cast::<u8>();
		assert!(!pool.owns(stack_ptr));

		unsafe { Allocator::deallocate(&pool, ptr.cast(), Layout::new::<u64>()) };
	}

	/// Test TypedPoolAllocator.
	#[test]
	fn test_typed_pool_allocator() {
		#[repr(C)]
		struct TestStruct {
			a: u64,
			b: u32,
			c: u16,
		}

		let pool: TypedPoolAllocator<TestStruct, ExponentialGrowth> = TypedPoolAllocator::new();

		let layout = Layout::new::<TestStruct>();
		let ptr = Allocator::allocate(&pool, layout).unwrap();

		// Write to the memory
		unsafe {
			let test_ptr = ptr.as_ptr().cast::<TestStruct>() as *mut TestStruct;
			(*test_ptr).a = 0xDEADBEEF;
			(*test_ptr).b = 0x12345678;
			(*test_ptr).c = 0xABCD;

			assert_eq!((*test_ptr).a, 0xDEADBEEF);
			assert_eq!((*test_ptr).b, 0x12345678);
			assert_eq!((*test_ptr).c, 0xABCD);
		}

		unsafe { Allocator::deallocate(&pool, ptr.cast(), layout) };
	}

	/// Test TypedPoolAllocator with capacity.
	#[test]
	fn test_typed_pool_with_capacity() {
		let pool: TypedPoolAllocator<u64, ExponentialGrowth> =
			TypedPoolAllocator::with_capacity(ExponentialGrowth, 50).unwrap();

		// Allocate all pre-allocated slots
		let mut ptrs = Vec::new();
		for _ in 0..50 {
			ptrs.push(Allocator::allocate(&pool, Layout::new::<u64>()).unwrap());
		}

		// Should be able to allocate more (growth)
		let extra = Allocator::allocate(&pool, Layout::new::<u64>()).unwrap();
		ptrs.push(extra);

		// Cleanup
		for ptr in ptrs {
			unsafe { Allocator::deallocate(&pool, ptr.cast(), Layout::new::<u64>()) };
		}
	}

	/// Test pool stress with many allocations and deallocations.
	#[test]
	fn test_pool_stress() {
		let pool = PoolAllocator::new(Layout::from_size_align(32, 8).unwrap(), ExponentialGrowth);

		for i in 0..1000 {
			let ptr = Allocator::allocate(&pool, Layout::from_size_align(32, 8).unwrap())
				.expect(&format!("Stress test failed at iteration {i}"));

			// Write pattern
			unsafe { ptr.cast::<u8>().write_bytes((i & 0xFF) as u8, 32) };

			// Immediately deallocate
			unsafe { Allocator::deallocate(&pool, ptr.cast(), Layout::from_size_align(32, 8).unwrap()) };
		}
	}

	/// Test pool stress with interleaved allocations.
	#[test]
	fn test_pool_stress_interleaved() {
		let pool = PoolAllocator::new(Layout::from_size_align(64, 8).unwrap(), ExponentialGrowth);
		let layout = Layout::from_size_align(64, 8).unwrap();

		let mut ptrs: Vec<Option<NonNull<[u8]>>> = (0..100).map(|_| None).collect();

		// Allocate all
		for (i, slot) in ptrs.iter_mut().enumerate() {
			let ptr = Allocator::allocate(&pool, layout).expect(&format!("Failed at allocation {i}"));
			unsafe { ptr.cast::<u8>().write_bytes(i as u8, 64) };
			*slot = Some(ptr);
		}

		// Deallocate every other one
		for (i, slot) in ptrs.iter_mut().enumerate() {
			if i % 2 == 0 {
				if let Some(ptr) = slot.take() {
					unsafe { Allocator::deallocate(&pool, ptr.cast(), layout) };
				}
			}
		}

		// Reallocate in the freed slots
		for (i, slot) in ptrs.iter_mut().enumerate() {
			if slot.is_none() {
				let ptr = Allocator::allocate(&pool, layout).expect(&format!("Failed at reallocation {i}"));
				unsafe { ptr.cast::<u8>().write_bytes((i + 128) as u8, 64) };
				*slot = Some(ptr);
			}
		}

		// Deallocate all
		for slot in ptrs.iter_mut() {
			if let Some(ptr) = slot.take() {
				unsafe { Allocator::deallocate(&pool, ptr.cast(), layout) };
			}
		}
	}

	/// Test pool multiple distinct allocations.
	#[test]
	fn test_pool_multiple_distinct() {
		let pool = PoolAllocator::new(Layout::from_size_align(64, 8).unwrap(), ExponentialGrowth);
		let layout = Layout::from_size_align(64, 8).unwrap();
		let mut ptrs = [None; 10];

		// Allocate all
		for slot in ptrs.iter_mut() {
			let ptr = Allocator::allocate(&pool, layout).expect("Failed to allocate");
			// Write a pattern
			unsafe { ptr.cast::<u8>().write_bytes(0xCD, 64) };
			*slot = Some(ptr);
		}

		// Verify all allocations are distinct
		for (i, ptr_i) in ptrs.iter().enumerate() {
			for (j, ptr_j) in ptrs.iter().enumerate() {
				if i != j {
					let addr_i = ptr_i.unwrap().as_ptr().cast::<u8>() as usize;
					let addr_j = ptr_j.unwrap().as_ptr().cast::<u8>() as usize;
					assert_ne!(addr_i, addr_j, "Allocations {} and {} have same address", i, j);
				}
			}
		}

		// Deallocate all
		for ptr in ptrs.iter().flatten() {
			unsafe { Allocator::deallocate(&pool, ptr.cast(), layout) };
		}
	}

	/// Test resize within block bounds.
	#[test]
	fn test_pool_resize_within_block() {
		let block_layout = Layout::from_size_align(128, 8).unwrap();
		let pool = PoolAllocator::new(block_layout, ExponentialGrowth);

		let small_layout = Layout::from_size_align(32, 8).unwrap();
		let ptr = Allocator::allocate(&pool, small_layout).unwrap();

		// Resize to larger (still within block size) should succeed
		let new_size = NonZero::new(64).unwrap();
		unsafe {
			Allocator::resize(&pool, ptr.cast(), small_layout, new_size).expect("Resize should succeed");
		}

		// Resize to block size should succeed
		let new_size = NonZero::new(128).unwrap();
		unsafe {
			Allocator::resize(&pool, ptr.cast(), small_layout, new_size).expect("Resize should succeed");
		}

		// Resize beyond block size should fail
		let new_size = NonZero::new(256).unwrap();
		unsafe {
			assert!(Allocator::resize(&pool, ptr.cast(), small_layout, new_size).is_err());
		}

		unsafe { Allocator::deallocate(&pool, ptr.cast(), small_layout) };
	}

	/// Test pool with large block size.
	#[test]
	fn test_pool_large_blocks() {
		let block_layout = Layout::from_size_align(Bytes::KiB(4).as_bytes(), 4096).unwrap();
		let pool = PoolAllocator::try_with_capacity(block_layout, ExponentialGrowth, 10).unwrap();

		// Helper for alignment check
		fn is_aligned(ptr: *const u8, align: usize) -> bool { ptr.addr() & (align - 1) == 0 }

		// Allocate several large blocks
		let mut ptrs = Vec::new();
		for _ in 0..10 {
			let ptr = Allocator::allocate(&pool, block_layout).unwrap();
			// Verify alignment
			assert!(
				is_aligned(ptr.as_ptr().cast::<u8>(), 4096),
				"Large block not aligned to 4096"
			);
			ptrs.push(ptr);
		}

		// Free all
		for ptr in ptrs {
			unsafe { Allocator::deallocate(&pool, ptr.cast(), block_layout) };
		}
	}

	/// Test pool reserve adds to capacity.
	#[test]
	fn test_pool_reserve() {
		let mut pool = PoolAllocator::new(Layout::new::<u64>(), ExponentialGrowth);

		assert_eq!(pool.capacity.get(), 0);
		assert_eq!(pool.free_list_len.get(), 0);

		pool.reserve(25).unwrap();

		assert_eq!(pool.capacity.get(), 25);
		assert_eq!(pool.free_list_len.get(), 25);

		pool.reserve(25).unwrap();

		assert_eq!(pool.capacity.get(), 50);
		assert_eq!(pool.free_list_len.get(), 50);
	}

	/// Test FreeNode size ensures minimum block size.
	#[test]
	fn test_pool_minimum_block_size() {
		// Even if we request tiny blocks, they should be at least FreeNode size
		let tiny_layout = Layout::from_size_align(1, 1).unwrap();
		let pool = PoolAllocator::new(tiny_layout, ExponentialGrowth);

		// Should be able to allocate (block is internally expanded to fit FreeNode)
		let ptr = Allocator::allocate(&pool, tiny_layout).unwrap();
		unsafe { Allocator::deallocate(&pool, ptr.cast(), tiny_layout) };

		// And reallocate (the freed block should be reusable)
		let ptr2 = Allocator::allocate(&pool, tiny_layout).unwrap();
		assert_eq!(ptr.as_ptr() as *const u8, ptr2.as_ptr() as *const u8);
		unsafe { Allocator::deallocate(&pool, ptr2.cast(), tiny_layout) };
	}
}
