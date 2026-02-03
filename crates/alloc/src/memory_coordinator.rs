// #![cfg(feature = "std")]

use saga_core::{
	alloc::{Layout, LayoutError},
	any::TypeId,
	cell::RefCell,
	fmt::Display,
	marker::PhantomData,
	num::NonZero,
	ops::Deref,
	panic::Location,
	ptr::{self, NonNull},
};

use saga_core::{
	alloc::{MemoryPool, layout_repeat},
	log::{info, trace, warn},
	mem::{Alignment, Bytes},
	num::NonMax,
	try_err,
};
use saga_sync::{
	Mutex,
	atomic::{AtomicPtr, AtomicU32, Ordering, Primitive},
};

use super::{AllocError, Allocator, FixedVec, boxed::Box};

type AllocatorId = NonMax<u8>;

// https://en.wikipedia.org/wiki/Orders_of_magnitude_(data)
const KIB_BIT_SHIFT: usize = Bytes::KiB(1).as_bytes().trailing_zeros() as usize; // 1 KiB = 2^10 bytes
const MIB_BIT_SHIFT: usize = Bytes::MiB(1).as_bytes().trailing_zeros() as usize; // 1 MiB = 2^20 bytes
const GIB_BIT_SHIFT: usize = Bytes::GiB(1).as_bytes().trailing_zeros() as usize; // 1 GiB = 2^30 bytes

// Constants from the talk.
// const PAGE_SIZE: usize = 64 * 1024; // 64 KiB = 2^16 bytes
// const PAGE_ALIGNMENT: usize = 1024 * 1024; // 1 MiB = 2^20 bytes

// const VIRTUAL_ADDRESS_RANGE_TO_TRACK: usize = 4 * 1024 * 1024 * 1024;
// const LOOKUP_TABLE_SIZE: usize = VIRTUAL_ADDRESS_RANGE_TO_TRACK / PAGE_ALIGNMENT;

const SIZE_OF_VIRTUAL_ADDRESS_RANGE: usize = Bytes::TiB(1).as_bytes();
const PAGE_SIZE: usize = Bytes::KiB(64).as_bytes(); // 64 KiB = 2^16 bytes
const PAGE_ALIGNMENT: usize = Bytes::MiB(1).as_bytes(); // 1 MiB = 2^20 bytes
const ALLOCATOR_MAP_SIZE: usize = SIZE_OF_VIRTUAL_ADDRESS_RANGE / PAGE_ALIGNMENT;

static ALLOCATOR_MAP: Mutex<[Option<AllocatorId>; ALLOCATOR_MAP_SIZE]> = Mutex::new([None; ALLOCATOR_MAP_SIZE]);

pub const MAX_ALLOCATORS: usize = AllocatorId::MAX.get() as usize;
// We build our own VTable to hide them behind thin pointers
// So what is actually stored is a pointer to the `vtable` field of the `AllocatorRepr<T>`
static REGISTERED_ALLOCATORS: [<AllocatorReprPtr as Primitive>::Atomic; MAX_ALLOCATORS] =
	[const { AtomicPtr::new(ptr::null_mut()) }; { AllocatorId::MAX.get() as usize }];

pub struct MemoryCoordinator {
	registered_allocators: FixedVec<Box<dyn Allocator>, MAX_ALLOCATORS>,
	registered_allocators_repr: FixedVec<<AllocatorReprPtr as Primitive>::Atomic, MAX_ALLOCATORS>,
	// thread_local stack: AllocatorStack,
}

impl MemoryCoordinator {
	pub const fn new() -> Self {
		Self {
			registered_allocators: FixedVec::new(),
			registered_allocators_repr: FixedVec::new(),
		}
	}

	fn active_allocator(&self) -> &dyn Allocator {
		// match self.stack {
		// 	None => DispatchAllocator,
		// 	Some(allocator) => allocator,
		// }

		todo!()
	}

	pub fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.active_allocator().allocate(layout)
	}

	pub unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		unsafe { self.active_allocator().deallocate(ptr, layout) }
	}

	#[cold]
	#[inline(never)]
	pub fn oom(&self, ptr: NonNull<u8>, layout: Layout, alloc: impl super::Allocator + Display) -> ! {
		// Handle OOM error here
		// This could be a panic, or a custom error handling logic
		panic!("Out of memory: failed to allocate {:#?} by {}", layout, alloc);
	}

	pub fn register_allocator<A: Allocator + 'static>(&mut self, allocator: A) -> Result<AllocatorId, A> {
		if self.registered_allocators.len() >= MAX_ALLOCATORS {
			return Err(allocator);
		}

		let alloc: Box<dyn Allocator> = crate::coerce_unsized!(Box::new(allocator));
		let _ = self.registered_allocators.push(alloc);
		let id = unsafe { NonMax::<u8>::new_unchecked(self.registered_allocators.len() as u8) };

		// let alloc = self.registered_allocators.last().unwrap();
		// let mut repr = AllocatorRepr::new(alloc.as_ref());
		// // Store the allocator in the global allocator list
		// REGISTERED_ALLOCATORS[id.get() as usize].store(&mut repr.vtable, Ordering::Release);

		Ok(id)
	}

	pub fn deregister_allocator(&self, info: &AllocationInfoInner) {
		let page_index = info.ptr.addr().get() >> MIB_BIT_SHIFT;
		assert!(page_index < ALLOCATOR_MAP_SIZE, "Pointer out of range");

		let mut map = ALLOCATOR_MAP.lock().unwrap();
		for page in map.iter_mut().skip(page_index).take(info.page_count) {
			*page = None;
		}
	}

	pub fn register_memory_owner(&self, info: &AllocationInfoInner, allocator_id: AllocatorId) {
		let page_index = info.ptr.addr().get() >> MIB_BIT_SHIFT;
		assert!(page_index < ALLOCATOR_MAP_SIZE, "Pointer out of range");

		let mut map = ALLOCATOR_MAP.lock().unwrap();
		for page in map.iter_mut().skip(page_index).take(info.page_count) {
			assert!(page.is_none(), "Page already owned by another allocator");
			*page = Some(allocator_id);
		}
	}

	pub fn deregister_memory_owner(&self, info: &AllocationInfoInner) {
		let page_index = info.ptr.addr().get() >> MIB_BIT_SHIFT;
		assert!(page_index < ALLOCATOR_MAP_SIZE, "Pointer out of range");

		let mut map = ALLOCATOR_MAP.lock().unwrap();
		for page in map.iter_mut().skip(page_index).take(info.page_count) {
			*page = None;
		}
	}

	pub fn memory_owner(&self, page: NonNull<u8>) -> impl Allocator {
		let page_index = page.addr().get() >> MIB_BIT_SHIFT;
		assert!(page_index < ALLOCATOR_MAP_SIZE, "Pointer out of range");

		let allocator_id = {
			let map = ALLOCATOR_MAP.lock().unwrap();
			map[page_index].expect("Pointer not owned by any allocator")
		};

		self.registered_allocators
			.get(allocator_id.get() as usize)
			.expect("Allocator not found for pointer")
			.as_ref()

		// let allocator =
		// 	NonNull::new(self.registered_allocators_repr[allocator_id.get() as usize].load(Ordering::Acquire))
		// 		.expect("Allocator not found for pointer");
		// unsafe { AllocatorImplRef::from_non_null(allocator) }
	}
}

impl Default for MemoryCoordinator {
	fn default() -> Self { Self::new() }
}

enum VirtualRequest<'a> {
	Reserve {
		size: usize,
		offset: usize,
	},
	Commit {
		info: &'a AllocationInfoInner,
		size: usize,
		offset: usize,
	},
	Decommit {
		info: &'a AllocationInfoInner,
		size: usize,
		offset: usize,
	},
}

pub struct PlatformPageAllocator {
	imp: crate::allocator::page::PlatformPageAllocator,
}

impl PlatformPageAllocator {
	#[inline(always)]
	pub fn page_size(&self) -> usize { PAGE_SIZE }
}

impl PlatformPageAllocator {
	pub fn request_pages(
		&self,
		owner: &dyn super::Allocator,
		layout: Layout,
		memory_location: MemoryPool,
	) -> Result<AllocationInfo, AllocError> {
		Err(AllocError)
	}

	pub fn release_pages(&self, info: AllocationInfo) {
		let info = info.inner();

		// Release pages here
		unsafe {
			self.imp.deallocate(
				info.ptr.cast(),
				Layout::from_size_align_unchecked(info.page_count * PAGE_SIZE, PAGE_ALIGNMENT),
			)
		};

		let page_index = info.ptr.addr().get() >> MIB_BIT_SHIFT;
		assert!(page_index < ALLOCATOR_MAP_SIZE, "Pointer out of range");

		let mut map = ALLOCATOR_MAP.lock().unwrap();
		for page in map.iter_mut().skip(page_index).take(info.page_count) {
			*page = None;
		}
	}

	pub fn request_virtual_pages(
		&self,
		owner: &dyn super::Allocator,
		info: Option<&AllocationInfo>,
		offset: usize,
		layout: Layout,
		ty: VirtualAllocType,
	) -> Result<AllocationInfo, AllocError> {
		Err(AllocError)
		// match info {
		// 	None => {
		// 		// TODO: Allocate page
		// 		Ok(AllocationInfo(AllocationInfoInner {
		// 			pool: todo!(),
		// 			ptr: todo!(),
		// 			page_count: todo!(),
		// 		}))
		// 	},
		// 	Some(info) => {
		// 		let base_addr = unsafe { info.inner().ptr.add(offset) }.addr().get();
		// 		let page_index = base_addr >> MIB_BIT_SHIFT;

		// 		Ok(AllocationInfo(AllocationInfoInner {
		// 			pool: info.pool,
		// 			ptr: unsafe { info.ptr.add(offset) },
		// 			page_count: info.page_count,
		// 		}))
		// 	},
		// }
	}
}

#[derive(Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct AllocationInfo(NonNull<AllocationInfoInner>);

impl AllocationInfo {
	pub fn inner(&self) -> &AllocationInfoInner { unsafe { self.0.as_ref() } }
}

impl Drop for AllocationInfo {
	fn drop(&mut self) {
		// Drop logic here
	}
}

// Stores page allocation information such as MemoryLocation, size, etc.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct AllocationInfoInner {
	pub pool: MemoryPool,
	pub ptr: NonNull<u8>,
	pub page_count: usize,
}

bitflags::bitflags! {
	/// Memory allocation types
	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
	pub struct VirtualAllocType: u8 {
		const COMMIT = 1 << 0;
		const RESERVE = 1 << 1;
	}
}

static CATEGORY_ID_ALLOCATOR: AtomicU32 = AtomicU32::new(1);

pub struct AllocStack {
	category: RawCategory,
	active_allocator: Option<AllocatorId>,
}

// std::thread_local! {
// 	static ALLOC_STACK: RefCell<AllocStack> = const { RefCell::new(AllocStack {
// 		category: Category::DEFAULT,
// 		active_allocator: None,
// 	}) };
// }

// https://github.com/id-Software/DOOM-3-BFG/blob/1caba1979589971b5ed44e315d9ead30b278d8b4/neo/idlib/sys/sys_alloc_tags.h
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RawCategory {
	id: u16,
}

impl RawCategory {
	pub const GENERAL: Self = unsafe { Self::new_unchecked("general", 0) };
	pub const DEFAULT: Self = Self::GENERAL;

	pub fn new(name: &str) -> Self {
		let id = CATEGORY_ID_ALLOCATOR.fetch_add(1, Ordering::Relaxed);
		if id == (u16::MAX as u32 + 1) {
			panic!("Too many categories allocated");
		}

		unsafe { Self::new_unchecked(name, id as u16) }
	}

	pub const unsafe fn new_unchecked(name: &str, id: u16) -> Self { RawCategory { id } }

	pub fn guard(&self) -> CategoryGuard { CategoryGuard::new(*self) }
}

pub struct Category<'a> {
	name: &'a str,
	category: RawCategory,
}

impl<'a> Category<'a> {
	pub fn new(name: &'a str) -> Self {
		let category = RawCategory::new(name);
		Self { name, category }
	}

	pub fn category(&self) -> RawCategory { self.category }

	pub fn guard(&self) -> CategoryGuard { CategoryGuard::new(self.category) }
}

pub struct CategoryGuard {
	prev_category: RawCategory,
}

impl CategoryGuard {
	pub fn new(category: RawCategory) -> Self {
		// ALLOC_STACK.with(|stack| {
		// 	let mut stack = stack.borrow_mut();
		// 	stack.category = category;
		// });
		Self {
			prev_category: category,
		}
	}
}

impl Drop for CategoryGuard {
	fn drop(&mut self) {
		// ALLOC_STACK.with(|stack| {
		// 	let mut stack = stack.borrow_mut();
		// 	stack.category = Category::DEFAULT;
		// });
	}
}

type DispatchHeapAllocator = HeapAllocator<Arena<policies::LinearGrowth, PageAllocator>>;
type DispatchBucketAllocator = BucketAllocator<Arena<policies::NoGrowth, PageAllocator>>;

pub struct DispatchAllocator {
	bucket_allocator: DispatchBucketAllocator,
	heap_allocator: DispatchHeapAllocator,
	page_allocator: PageAllocator,
}

impl DispatchAllocator {
	fn allocator(&self, layout: Layout) -> &dyn Allocator {
		const KB_1: usize = 1024;
		const KB_64: usize = 64 * 1024;
		// TODO: Take alignment into account
		match (layout.size(), layout.align()) {
			(0..KB_1, _) => &self.bucket_allocator,
			(KB_1..KB_64, _) => &self.heap_allocator,
			(_, _) => &self.page_allocator,
		}
	}
}

unsafe impl super::Allocator for DispatchAllocator {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocator(layout).allocate(layout) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator(layout).allocate_zeroed(layout)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { self.allocator(layout).deallocate(ptr, layout) }

	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator(old_layout).grow(ptr, old_layout, new_layout)
	}

	unsafe fn grow_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator(old_layout).grow_zeroed(ptr, old_layout, new_layout)
	}

	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator(old_layout).shrink(ptr, old_layout, new_layout)
	}

	unsafe fn grow_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		self.allocator(layout).grow_in_place(ptr, layout, new_size)
	}

	unsafe fn grow_zeroed_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		self.allocator(layout).grow_zeroed_in_place(ptr, layout, new_size)
	}

	unsafe fn shrink_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		self.allocator(layout).shrink_in_place(ptr, layout, new_size)
	}
}

pub struct PageAllocator {
	inner: PlatformPageAllocator,
}

unsafe impl super::Allocator for PageAllocator {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		// Allocate memory here
		Err(AllocError)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		// Deallocate memory here
	}
}

pub struct HeapAllocatorState {
	free_list: intrusive_collections::RBTree<HeapAllocationAdapter>,
	// TODO: Change this to a fixed queue instead of a fixed vec
	recently_freed: FixedVec<NonNull<HeapAllocation>, 64>,
}

/// Uses a intrusive red black tree to store free blocks and uses a heuristic of
/// preferring recently freed memory followed by best fit. We then add
/// headers and post-headers to the allocations to provide tracking
/// information.
///
/// A custom dlmalloc type allocator using an rbtree for acceleration.
/// Maintains a short list of recently deleted blocks and quickly falls back
/// to best-size based strategies.
pub struct HeapAllocator<A = Global> {
	// free: RefCell<intrusive_collections::RBTree<HeapAllocationAdapter>>,
	// recently_freed: RefCell<FixedVec<NonNull<HeapAllocation>, 64>>,
	state: RefCell<HeapAllocatorState>,
	alloc: A,
}

impl<A> HeapAllocator<A> {
	pub fn new() -> Self
	where
		A: Clone + Default,
	{
		Self::new_in(A::default())
	}

	pub fn new_in(alloc: A) -> Self {
		Self {
			// free: intrusive_collections::RBTree::new(HeapAllocationAdapter::new()),
			// recently_freed: RefCell::new(FixedVec::new()),
			state: RefCell::new(HeapAllocatorState {
				free_list: intrusive_collections::RBTree::new(HeapAllocationAdapter::NEW),
				recently_freed: FixedVec::new(),
			}),
			alloc,
		}
	}
}

impl<A: super::Allocator> HeapAllocator<A> {
	pub fn alloc(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		pub struct HeapAllocationLayout {
			layout: Layout,
			data_offset: usize,
		}

		impl HeapAllocationLayout {
			pub fn new(layout: Layout) -> Result<Self, LayoutError> {
				let (layout, data_offset) = Layout::new::<HeapAllocation>().extend(layout)?;
				Ok(Self { layout, data_offset })
			}
		}

		let allocation_layout = HeapAllocationLayout::new(layout).map_err(|_| AllocError)?;
		let ptr = self.alloc.allocate(allocation_layout.layout)?;

		let allocation = ptr.cast::<HeapAllocation>();
		unsafe {
			allocation.write(HeapAllocation {
				link: RBTreeLink::new(),
				layout: (layout.size(), Alignment::from_layout(&layout)),
			})
		};

		let state = self.state.borrow();

		let cursor = state.free_list.upper_bound(intrusive_collections::Bound::Included(&unsafe {
			allocation.as_ref().layout
		}));

		if let Some(node) = cursor.get() {
			info!("Found a free block for allocation: {:#?}", node.layout);
			// We found a free block that is larger than the requested layout
			// if allocation.layout.size() >= allocation_layout.layout.size() {
			// 	// Remove the allocation from the free list
			// 	self.free.remove(node);
			// 	// Return the pointer to the allocated memory
			// 	return Ok(unsafe { ptr.byte_add(allocation_layout.data_offset) });
			// }
		}

		Ok(unsafe { ptr.byte_add(allocation_layout.data_offset) })
	}

	pub fn dealloc(&self, ptr: NonNull<u8>, _layout: Layout) {
		let shifted_ptr = unsafe { ptr.byte_sub(HeapAllocation::SIZE).cast::<HeapAllocation>() };

		let mut state = self.state.borrow_mut();
		if let Err(shifted_ptr) = state.recently_freed.push(shifted_ptr) {
			// 1. Remove the oldest allocation from the recently freed list,
			// 2. Add the new one
			// 3. Add the old one back to the free list
			// The oldest allocation is in the top so we shift it to the back
			state.recently_freed.rotate_left(1);

			state.recently_freed.push(shifted_ptr).expect("This should never fail");

			let old_allocation =
				unsafe { UnsafeRef::from_raw(state.recently_freed.pop().expect("This should never fail").as_ptr()) };
			state.free_list.insert(old_allocation);
		}
	}
}

unsafe impl<A: super::Allocator> super::Allocator for HeapAllocator<A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		// Allocate memory here
		Err(AllocError)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		// Deallocate memory here
	}
}

use intrusive_collections::{RBTreeLink, UnsafeRef, intrusive_adapter};

struct HeapAllocation {
	link: intrusive_collections::RBTreeLink,
	layout: (usize, Alignment),
}

intrusive_adapter!(
	HeapAllocationAdapter = intrusive_collections::UnsafeRef<HeapAllocation> : HeapAllocation {
		link => intrusive_collections::RBTreeLink
	}
);

impl<'a> intrusive_collections::KeyAdapter<'a> for HeapAllocationAdapter {
	type Key = (usize, Alignment);

	fn get_key(&self, allocation: &'a HeapAllocation) -> Self::Key { allocation.layout }
}

pub struct BucketAllocatorDescriptor {
	min_size: usize,
	max_size: usize,
}

/// Handles smaller allocations < 1KiB.
/// Uses a log2 based bucket sizing scheme.
/// Each bucket manages its own memory pages.
pub struct BucketAllocator<A: super::Allocator = Global> {
	min_size: usize,
	max_size: usize,
	// 64 is already a lot of buckets (covers 1 byte to 4 Exabytes)
	// On average people use 8-16 buckets, maybe we can reduce this to 32
	buckets: FixedVec<PoolAllocator<ExponentialGrowth, A>, 64>,
}

impl<A: super::Allocator> BucketAllocator<A> {
	// region: Constructors

	pub fn new(desc: BucketAllocatorDescriptor) -> Self
	where
		A: Clone + Default,
	{
		Self::new_in(desc, A::default())
	}

	pub fn new_in(desc: BucketAllocatorDescriptor, alloc: A) -> Self
	where
		A: Clone,
	{
		assert!(desc.min_size <= desc.max_size, "min_size must be <= max_size");
		assert!(desc.min_size.is_power_of_two(), "min_size must be a power of two");
		assert!(desc.max_size.is_power_of_two(), "max_size must be a power of two");

		let bucket_count = (desc.max_size - desc.min_size)
			.checked_add(1)
			.expect("Too large size range for buckets")
			.trailing_zeros() as usize;

		info!("Creating {} buckets", bucket_count);

		let buckets = super::FixedVec::from_iter((0..bucket_count).map(|i| {
			let size = bucket_index_to_size(i, desc.min_size);
			PoolAllocator::new_in(
				unsafe { Layout::from_size_align_unchecked(size, size) },
				Default::default(),
				alloc.clone(),
			)
		}));

		Self {
			min_size: desc.min_size,
			max_size: desc.max_size,
			buckets,
		}
	}

	// endregion: Constructors

	pub fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		// We are going to take the easy route and always pad the layout so we
		// immediately allocate from the bucket that fits the padded size.
		let bucket_index = size_to_bucket_index(layout.pad_to_align().size(), self.min_size);
		if bucket_index >= self.buckets.len() {
			trace!("Requested allocation {layout:#?} is too large (max: {:#?})", unsafe {
				Layout::from_size_align_unchecked(self.max_size, self.max_size)
			});
			// Too large for our buckets, allocate directly
			return Err(AllocError);
		}

		trace!("Trying to allocate from bucket {bucket_index}: {layout:#?}");

		match zeroed {
			true => self.buckets[bucket_index].allocate_zeroed(layout),
			false => self.buckets[bucket_index].allocate(layout),
		}
	}

	// fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
	// let bucket_index = size_to_bucket_index(layout.size(), self.min_size);
	// if bucket_index >= self.buckets.len() {
	// 	// Too large for our buckets, allocate directly
	// 	return Err(AllocError);
	// }

	// trace!("Trying to allocate from bucket {bucket_index}: {layout:#?}");

	// // TODO: We need to handle alignment here
	// // - Option 1: We either let the bucket handle the alignment and if it can't we try to allocate from a bucket
	// // for a bigger size. This also means each bucket needs to keep track how much padding each allocation has.
	// // - Option 2: We pad the layout right here and allocate from the bucket that fits the padded size.
	// match self.buckets[bucket_index].allocate(layout) {
	// 	// Since the alignment of the block is either higher or equal to the alignment of the layout we can just return the pointer
	// 	Ok(ptr) => {
	// 		trace!("Allocated from bucket {bucket_index}: {ptr:#?}");
	// 		Ok(ptr)
	// 	},
	// 	Err(_) => {
	// 		// TODO: We need to align the returned pointer and store the information in some way
	// 		self.allocate(layout.pad_to_align())
	// 	},
	// }
	// }

	pub unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError> {
		let Some(new_size) = NonZero::new(new_layout.size()) else {
			unsafe { self.deallocate(ptr.cast(), old_layout) };
			return Ok(NonNull::slice_from_raw_parts(ptr, 0));
		};

		match unsafe { self.resize(ptr, old_layout, new_size, zeroed) } {
			Ok(_) => Ok(NonNull::slice_from_raw_parts(ptr, new_layout.size())),
			Err(AllocatorError::OutOfMemory) => {
				let new_bucket_index = size_to_bucket_index(new_layout.pad_to_align().size(), self.min_size);
				if new_bucket_index >= self.buckets.len() {
					warn!("Pointer {ptr:p} cannot be grown to {new_layout:#?}");
					return Err(AllocError);
				}

				trace!("Growing bucket {new_bucket_index} for pointer {ptr:p} to {new_layout:#?}");
				match zeroed {
					true => unsafe { self.buckets[new_bucket_index].grow_zeroed(ptr, old_layout, new_layout) },
					false => unsafe { self.buckets[new_bucket_index].grow(ptr, old_layout, new_layout) },
				}
			},
			Err(_) => {
				warn!("Pointer {ptr:p} cannot be reallocated to {new_layout:#?}");
				Err(AllocError)
			},
		}
	}

	pub unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
		zeroed: bool,
	) -> Result<(), AllocatorError> {
		let old_bucket_index = size_to_bucket_index(layout.size(), self.min_size);
		if old_bucket_index >= self.buckets.len() {
			// Not owned by us
			warn!("Pointer {ptr:p} was not allocated by this allocator");
			return Err(AllocatorError::InvalidPointer);
		}

		let new_bucket_index = size_to_bucket_index(new_size.get(), self.min_size);
		match (old_bucket_index, new_bucket_index) {
			(old, new) if old == new => {
				// Same bucket, just grow in place
				trace!("Growing in place for pointer {ptr:p}");
				match zeroed {
					true => unsafe { self.buckets[old_bucket_index].grow_zeroed_in_place(ptr, layout, new_size) },
					false => unsafe { self.buckets[old_bucket_index].grow_in_place(ptr, layout, new_size) },
				}
			},
			(old, new) if old > new => {
				// We can shrink the allocation in the same bucket
				trace!("Shrinking bucket {old} to {new} for pointer {ptr:p}");
				unsafe { self.buckets[old_bucket_index].shrink_in_place(ptr, layout, new_size) }
			},
			_ => Err(AllocError),
		}
		.map_err(|_| AllocatorError::OutOfMemory)
	}
}

unsafe impl<A: super::Allocator> super::Allocator for BucketAllocator<A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, true) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let bucket_index = size_to_bucket_index(layout.pad_to_align().size(), self.min_size);
		if bucket_index < self.buckets.len() {
			// Not owned by us
			warn!("Pointer {ptr:p} with layout {layout:#?} was not allocated by this allocator");
			return;
		}

		unsafe { self.buckets[bucket_index].deallocate(ptr, layout) };
	}

	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		core::hint::assert_unchecked(new_layout.size() >= old_layout.size());
		self.reallocate(ptr, old_layout, new_layout, false)
	}

	unsafe fn grow_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		core::hint::assert_unchecked(new_layout.size() >= old_layout.size());
		self.reallocate(ptr, old_layout, new_layout, true)
	}

	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		core::hint::assert_unchecked(new_layout.size() <= old_layout.size());
		self.reallocate(ptr, old_layout, new_layout, false)
	}

	unsafe fn grow_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		core::hint::assert_unchecked(new_size.get() >= layout.size());
		self.resize(ptr, layout, new_size, false).map_err(From::from)
	}

	unsafe fn grow_zeroed_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		core::hint::assert_unchecked(new_size.get() >= layout.size());
		self.resize(ptr, layout, new_size, true).map_err(From::from)
	}

	unsafe fn shrink_in_place(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		core::hint::assert_unchecked(new_size.get() <= layout.size());
		self.resize(ptr, layout, new_size, false).map_err(From::from)
	}
}

fn size_to_bucket_index(size: usize, min_size: usize) -> usize {
	let log2 = size.next_power_of_two().trailing_zeros() as usize;
	log2.saturating_sub(min_size)
}

fn bucket_index_to_size(index: usize, min_size: usize) -> usize { 1 << (index + min_size) }

// Only tracking anything that is bigger than 1MiB
pub struct AllocationTracker {
	location: Location<'static>,
	memory_location: MemoryPool,
	timestamp: u64,
	category: RawCategory,
	// In a real engine, this would also include a category ID, thread ID, etc.
}

impl AllocationTracker {
	pub fn new(location: Location<'static>, memory_location: MemoryPool) -> Self {
		Self {
			location,
			memory_location,
			timestamp: 0,
			category: RawCategory::GENERAL,
		}
	}

	pub fn track(&self) -> TrackerId {
		// Track allocation here
		todo!()
	}

	pub fn untrack(&self, id: TrackerId) {
		// Untrack allocation here
	}
}

bit_struct::enums! {
	pub TrackerInfoType { Embedded, External }
}

bit_struct::bit_struct! {
	// u8 is the base storage type. This can be any multiple of 8
	pub struct TrackerId(u32) {
		tracker_ty: TrackerInfoType,
		id_or_info: bit_struct::u31,
	}

	// u8 is the base storage type. This can be any multiple of 8
	pub struct EmbeddedTrackerId(bit_struct::u31) {
		// custom info
		footer_info: bit_struct::u3,
		category: u8,
		// the size of the allocation in bytes (less than 1MiB)
		allocation_size: bit_struct::u20,
	}
}

pub struct RawTrackerId(bit_struct::u31);

impl RawTrackerId {
	pub const MAX: u32 = (1 << 31) - 1;
}

impl TrackerId {
	fn unpack(mut self) -> UnpackedTrackerId {
		match self.tracker_ty().get() {
			TrackerInfoType::Embedded => {
				let mut unpacked = unsafe { EmbeddedTrackerId::from_unchecked(self.id_or_info().get()) };
				UnpackedTrackerId::Embedded {
					footer_info: unpacked.footer_info().get(),
					category: unpacked.category().get(),
					allocation_size: unpacked.allocation_size().get(),
				}
			},
			TrackerInfoType::External => UnpackedTrackerId::External(self.id_or_info().get()),
		}
	}
}

#[derive(Debug, PartialEq)]
enum UnpackedTrackerId {
	Embedded {
		footer_info: bit_struct::u3,
		category: u8,
		allocation_size: bit_struct::u20,
	},
	External(bit_struct::u31),
}

impl UnpackedTrackerId {
	pub fn pack(self) -> TrackerId {
		match self {
			UnpackedTrackerId::Embedded {
				footer_info,
				category,
				allocation_size,
			} => TrackerId::new(
				TrackerInfoType::Embedded,
				EmbeddedTrackerId::new(footer_info, category, allocation_size).raw(),
			),
			UnpackedTrackerId::External(id) => TrackerId::new(TrackerInfoType::External, id),
		}
	}
}

#[derive(Debug, PartialEq, deku::DekuRead, deku::DekuWrite)]
#[deku(id_type = "u32", bits = 1, endian = "big")]
enum DekuUnpackedTrackerId {
	#[deku(id = 0x0)]
	Embedded {
		#[deku(bits = 3)]
		footer_info: u8,
		#[deku(bits = 8)]
		category: u8,
		#[deku(bits = 20)]
		allocation_size: u32,
	},
	#[deku(id = 0x1)]
	External(#[deku(bits = 31)] u32),
}

#[repr(transparent)]
struct AllocatorImplRef<'a>(NonNull<WithTypeInfo<AllocatorVTable>>, PhantomData<&'a ()>);

impl AllocatorImplRef<'_> {
	pub const unsafe fn from_raw(handle: *mut WithTypeInfo<AllocatorVTable>) -> Self {
		debug_assert!(!handle.is_null());
		Self(unsafe { NonNull::new_unchecked(handle) }, PhantomData)
	}

	pub const unsafe fn from_non_null(handle: NonNull<WithTypeInfo<AllocatorVTable>>) -> Self {
		Self(handle, PhantomData)
	}

	pub fn downcast_ref<A: super::Allocator + 'static>(&self) -> Option<&A> {
		AllocatorRepr::<A>::downcast_ref(self.0.cast())
	}

	pub fn downcast_mut<A: super::Allocator + 'static>(&mut self) -> Option<&mut A> {
		AllocatorRepr::<A>::downcast_mut(self.0.cast())
	}
}

unsafe impl super::Allocator for AllocatorImplRef<'_> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let alloc = unsafe { self.0.as_ref().vtable.allocate };
		unsafe { alloc(NonNull::from(&self.0.as_ref().vtable), layout, false) }
	}

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let alloc = unsafe { self.0.as_ref().vtable.allocate };
		unsafe { alloc(NonNull::from(&self.0.as_ref().vtable), layout, true) }
	}

	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		let realloc = unsafe { self.0.as_ref().vtable.reallocate };
		unsafe {
			realloc(
				NonNull::from(&self.0.as_ref().vtable),
				ptr,
				old_layout,
				new_layout,
				false,
			)
		}
	}

	unsafe fn grow_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		let realloc = unsafe { self.0.as_ref().vtable.reallocate };
		unsafe {
			realloc(
				NonNull::from(&self.0.as_ref().vtable),
				ptr,
				old_layout,
				new_layout,
				true,
			)
		}
	}

	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		let realloc = unsafe { self.0.as_ref().vtable.reallocate };
		unsafe {
			realloc(
				NonNull::from(&self.0.as_ref().vtable),
				ptr,
				old_layout,
				new_layout,
				false,
			)
		}
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let dealloc = unsafe { self.0.as_ref().vtable.deallocate };
		unsafe { dealloc(NonNull::from(&self.0.as_ref().vtable), ptr, layout) }
	}
}

#[repr(C)]
pub struct WithTypeInfo<T> {
	vtable: T,
	type_id: TypeId,
}

impl<T> WithTypeInfo<T> {
	pub fn is<U: 'static>(&self) -> bool { self.type_id == TypeId::of::<U>() }
}

#[repr(C)]
pub struct WithLayout<T> {
	layout: Layout,
	data: WithTypeInfo<T>,
}

type AllocatorReprPtr = NonNull<WithTypeInfo<AllocatorVTable>>;

// https://github.com/Michael-F-Bryan/thin-trait-objects/tree/master
// https://adventures.michaelfbryan.com/posts/ffi-safe-polymorphism-in-rust/
#[repr(C)]
struct AllocatorRepr<A> {
	// Should we store the vtable as a reference instead of directly in the struct? This would allow us to use the same vtable for all instances of the same type.
	// and reduce the size of the struct. However it would add an extra indirection when accessing the vtable.
	// vtable: &'static WithTypeInfo<AllocatorVTable>,
	vtable: WithTypeInfo<AllocatorVTable>,
	alloc: A,
}

impl<A: super::Allocator + 'static> AllocatorRepr<A> {
	pub fn new(alloc: A) -> Self {
		Self {
			vtable: WithTypeInfo {
				type_id: TypeId::of::<A>(),
				vtable: Self::vtable(),
			},
			alloc,
		}
	}

	fn vtable() -> AllocatorVTable {
		unsafe fn allocate<A: super::Allocator>(
			alloc: NonNull<AllocatorVTable>,
			layout: Layout,
			zeroed: bool,
		) -> Result<NonNull<[u8]>, AllocError> {
			let repr = alloc.cast::<AllocatorRepr<A>>().as_ref();
			match zeroed {
				true => repr.alloc.allocate_zeroed(layout),
				false => repr.alloc.allocate(layout),
			}
		}

		unsafe fn allocate_zeroed<A: super::Allocator>(
			alloc: NonNull<AllocatorVTable>,
			layout: Layout,
		) -> Result<NonNull<[u8]>, AllocError> {
			let repr = alloc.cast::<AllocatorRepr<A>>().as_ref();
			repr.alloc.allocate_zeroed(layout)
		}

		unsafe fn resize<A: super::Allocator>(
			alloc: NonNull<AllocatorVTable>,
			ptr: NonNull<u8>,
			layout: Layout,
			new_size: NonZero<usize>,
			zeroed: bool,
		) -> Result<(), AllocError> {
			let repr = alloc.cast::<AllocatorRepr<A>>().as_ref();
			match zeroed {
				true => repr.alloc.resize(ptr, layout, new_size),
				false => repr.alloc.resize_zeroed(ptr, layout, new_size),
			}
		}

		unsafe fn reallocate<A: super::Allocator>(
			alloc: NonNull<AllocatorVTable>,
			ptr: NonNull<u8>,
			old_layout: Layout,
			new_layout: Layout,
			zeroed: bool,
		) -> Result<NonNull<[u8]>, AllocError> {
			let repr = alloc.cast::<AllocatorRepr<A>>().as_ref();
			match zeroed {
				true => repr.alloc.reallocate_zeroed(ptr, old_layout, new_layout),
				false => repr.alloc.reallocate(ptr, old_layout, new_layout),
			}
		}

		unsafe fn deallocate<A: super::Allocator>(handle: NonNull<AllocatorVTable>, ptr: NonNull<u8>, layout: Layout) {
			let repr = handle.cast::<AllocatorRepr<A>>().as_ref();
			repr.alloc.deallocate(ptr, layout)
		}

		AllocatorVTable {
			allocate: allocate::<A>,
			resize: resize::<A>,
			reallocate: reallocate::<A>,
			deallocate: deallocate::<A>,
		}
	}
}

impl<A: 'static> AllocatorRepr<A> {
	pub fn downcast_ref<'a>(this: AllocatorReprPtr) -> Option<&'a A> {
		if unsafe { this.as_ref().is::<A>() } {
			// SAFETY: We just did a type check
			let repr = this.cast::<Self>();
			unsafe { Some(&repr.as_ref().alloc) }
		} else {
			None
		}
	}

	pub fn downcast_mut<'a>(this: AllocatorReprPtr) -> Option<&'a mut A> {
		if unsafe { this.as_ref().is::<A>() } {
			// SAFETY: We just did a type check
			let mut repr = this.cast::<Self>();
			unsafe { Some(&mut repr.as_mut().alloc) }
		} else {
			None
		}
	}
}

use crate::{
	Global,
	SizedTypeProperties,
	allocator::{
		AllocatorError,
		Arena,
		building_blocks::free_list,
		dynamic::DynAllocatorVTable,
		policies::{self, ExponentialGrowth},
		strategy::{arena, pool::PoolAllocator},
	},
	boxed,
	collections::{self, SinglyLinkedList, singly_linked_list},
	embedded_free_list,
	str,
};

// Instead of having every method variant (like, [`Allocator::allocate`, `Allocator::allocate_zeroed`]) in the vtable,
// we create a single method that takes a arguments to indicate the desired behaviour. This reduces the size of the vtable.
// What we also could do is something similar to *Odin-lang* and have a single method that takes an enum to indicate the desired function to call.
// This would reduce the size of the vtable even more but requires a bit more work.
// It would still be as fast as a normal function call since the compiler can inline the functions on each branch of the enum.
//
#[repr(C)]
#[allow(clippy::type_complexity)]
struct AllocatorVTable {
	allocate: unsafe fn(NonNull<Self>, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError>,
	resize: unsafe fn(
		NonNull<Self>,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
		zeroed: bool,
	) -> Result<(), AllocError>,
	reallocate: unsafe fn(
		NonNull<Self>,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError>,
	deallocate: unsafe fn(NonNull<Self>, ptr: NonNull<u8>, layout: Layout),
}

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum AllocatorMode {
	// GetName,
	// SetName,
	Allocate {
		layout: Layout,
	},
	AllocateZeroed {
		layout: Layout,
	},
	Reallocate {
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	},
	ReallocateZeroed {
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	},
	Deallocate {
		ptr: NonNull<u8>,
		layout: Layout,
	},
	// DeallocateAll,
	// QueryFeatures,
	// QueryInfo,
}

unsafe fn allocator_proc<A: super::Allocator>(
	alloc: NonNull<AllocatorVTable>,
	mode: AllocatorMode,
) -> Result<NonNull<[u8]>, AllocError> {
	unsafe {
		let repr = alloc.cast::<AllocatorRepr<A>>().as_ref();
		match mode {
			AllocatorMode::Allocate { layout } => repr.alloc.allocate(layout),
			AllocatorMode::AllocateZeroed { layout } => repr.alloc.allocate_zeroed(layout),
			AllocatorMode::Reallocate {
				ptr,
				old_layout,
				new_layout,
			} => repr.alloc.reallocate(ptr, old_layout, new_layout),
			AllocatorMode::ReallocateZeroed {
				ptr,
				old_layout,
				new_layout,
			} => repr.alloc.reallocate_zeroed(ptr, old_layout, new_layout),
			AllocatorMode::Deallocate { ptr, layout } => {
				repr.alloc.deallocate(ptr, layout);
				Ok(NonNull::from(&[]))
			},
			// AllocatorMode::QueryFeatures | AllocatorMode::QueryInfo => todo!(),
		}
	}
}

#[cfg(test)]
mod tests {
	use bit_struct::{u3, u20};
	use deku::{DekuContainerRead, DekuContainerWrite};

	use super::*;
	use crate::allocator::{
		Allocator,
		AllocatorExt,
		tagged_frame::{DEFAULT_CPU_BLOCK_SIZE, TaggedFrameAllocatorDescriptor, TaggedFrameHeap},
	};

	#[derive(Debug, Default, Clone, Copy)]
	struct Vec3 {
		x: f32,
		y: f32,
		z: f32,
	}

	#[repr(C, align(32))]
	#[derive(Debug, Default, Clone, Copy)]
	struct Vec3A {
		x: f32,
		y: f32,
		z: f32,
	}

	#[test]
	fn test_allocator() {
		test_log::env_logger::builder().filter_level(log::LevelFilter::Trace).init();

		let bucket = BucketAllocator::<Global>::new(BucketAllocatorDescriptor {
			min_size: 1,
			max_size: Bytes::KiB(1).as_bytes(),
		});

		let transform = bucket.allocate_boxed(Vec3::default()).unwrap();
		assert!(Box::as_ptr(&transform).is_aligned());

		let transform = bucket.allocate_boxed(Vec3A::default()).unwrap();
		assert!(Box::as_ptr(&transform).is_aligned());
	}
	#[derive(Debug, PartialEq, deku::DekuRead, deku::DekuWrite)]
	#[deku(endian = "little")]
	struct S {
		data_00: u8,
		data_01: u16,
		data_02: u32,
	}

	#[test]
	fn test_tracker() {
		let id = unsafe {
			TrackerId::from_unchecked(u32::from_be_bytes([0b0000_0000, 0b0001_0000, 0b0000_0100, 0b0000_0000]))
		};

		assert_eq!(
			id.unpack(),
			UnpackedTrackerId::Embedded {
				footer_info: u3!(0b000),
				allocation_size: u20!(1024),
				category: 0b0000_0001,
			}
		);
	}
}
