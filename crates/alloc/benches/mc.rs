#![allow(dead_code)]

use saga_core::{
	alloc::{Layout, LayoutError},
	any::TypeId,
	cell::RefCell,
	marker::PhantomData,
	num::NonZero,
	ops::Deref,
	panic::Location,
	ptr::{self, NonNull},
};
use std::{
	fmt::{Debug, Display, Formatter},
	mem::{ManuallyDrop, MaybeUninit},
	rc::Rc,
	sync::{LazyLock, OnceLock, atomic::AtomicU8},
	thread::LocalKey,
};

use saga_alloc::Usage;
use saga_core::{
	alloc::{Allocator as CoreAllocator, MemoryPool, layout_repeat},
	mem::{Alignment, Bytes},
	num::NonMax,
	try_err,
};
use log::{info, trace, warn};
use saga_sync::{
	Mutex,
	SpinMutex,
	atomic::{AtomicPtr, AtomicU32, Ordering, Primitive},
};

use saga_alloc::{
	AllocError,
	FixedVec,
	Global,
	allocator::{
		AllocatorError,
		Arena,
		DerefAdapter,
		page::{self, Allocation, AllocationInfo},
		policies::{ExponentialGrowth, LinearGrowth, NoGrowth},
		pool::PoolAllocator,
	},
	boxed::{self, Box},
};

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

static STATE: LazyLock<MemoryCoordinatorState> = LazyLock::new(MemoryCoordinatorState::new);

pub const MAX_ALLOCATORS: usize = AllocatorId::MAX.get() as usize;

thread_local! {
	static ACTIVE_ALLOCATOR: RefCell<Option<AllocatorId>> = RefCell::new(None);
	static ACTIVE_CATEGORY: RefCell<RawCategory> = RefCell::new(RawCategory::GENERAL);
}

struct MemoryCoordinatorState {
	platform_page_allocator: PlatformPageAllocator,
	dispatch_allocator: SpinMutex<DispatchAllocator>,

	allocator_map: SpinMutex<[Option<AllocatorId>; ALLOCATOR_MAP_SIZE]>,
	registered_allocators: SpinMutex<FixedVec<Box<dyn CoreAllocator + Send>, MAX_ALLOCATORS>>,
	// We build our own VTable to hide them behind thin pointers
	// So what is actually stored is a pointer to the `vtable` field of the `AllocatorRepr<T>`
	registered_allocators_repr: [<AllocatorReprPtr as Primitive>::Atomic; MAX_ALLOCATORS],
	allocator_count: AtomicU8,
}

static_assertions::assert_impl_all!(MemoryCoordinatorState: Send, Sync);

impl MemoryCoordinatorState {
	pub fn new() -> Self {
		Self {
			platform_page_allocator: PlatformPageAllocator::new(),
			allocator_map: SpinMutex::new([None; ALLOCATOR_MAP_SIZE]),
			dispatch_allocator: SpinMutex::new(DispatchAllocator {
				bucket_allocator: BucketAllocator::new_in(
					BucketAllocatorDescriptor {
						min_size: 0,
						max_size: Bytes::KiB(1).as_bytes(),
					},
					Global,
				),
				heap_allocator: HeapAllocator::new_in(Global),
				page_allocator: PageAllocator::new(),
			}),
			registered_allocators: SpinMutex::new(FixedVec::new()),
			registered_allocators_repr: [const { AtomicPtr::new(ptr::null_mut()) }; MAX_ALLOCATORS],
			allocator_count: AtomicU8::new(0),
		}
	}
}

pub trait Allocator: CoreAllocator + Display + Debug + Usage {}
impl<A: CoreAllocator + Display + Debug + Usage + ?Sized> Allocator for A {}

pub struct MemoryCoordinator;

impl MemoryCoordinator {
	pub const fn new() -> Self { Self }

	fn active_allocator(&self) -> &dyn Allocator {
		// match self.stack {
		// 	None => DispatchAllocator,
		// 	Some(allocator) => allocator,
		// }

		todo!()
	}

	#[cold]
	#[inline(never)]
	pub fn oom(&self, ptr: Option<NonNull<u8>>, layout: Layout, alloc: &dyn Allocator) -> ! {
		// Handle OOM error here
		// This could be a panic, or a custom error handling logic
		panic!("Out of memory: failed to allocate {:#?} by {}", layout, alloc);
	}

	pub fn register_allocator<A: CoreAllocator + Send + 'static>(&self, allocator: A) -> Result<AllocatorId, A> {
		// if self.registered_allocators.lock().len() >= MAX_ALLOCATORS {
		// 	return Err(allocator);
		// }

		if STATE.allocator_count.load(Ordering::Acquire) as usize >= MAX_ALLOCATORS {
			return Err(allocator);
		}

		let id = NonMax::<u8>::new(STATE.allocator_count.fetch_add(1, Ordering::AcqRel) + 1)
			.expect("Allocator ID overflowed");

		let mut repr = Box::new(AllocatorRepr::new(allocator));

		// let alloc: Box<> = boxed::cast_dyn!(Box::new(allocator));
		// let _ = self.registered_allocators.push(alloc);
		// let id = unsafe { NonMax::<u8>::new_unchecked(self.registered_allocators.len() as u8) };
		// let alloc = self.registered_allocators.last().unwrap();

		// Store the allocator in the global allocator list
		STATE.registered_allocators_repr[id.get() as usize].store(&mut repr.vtable, Ordering::Release);

		Ok(id)
	}

	/// # Safety
	/// The caller must ensure that no other references to the allocator exist.
	/// Deregistering an allocator that is still in use will lead to undefined behavior
	pub unsafe fn deregister_allocator(&self, id: AllocatorId) {
		// let allocator = MC_STATE
		// 	.registered_allocators_repr
		// 	.get(id.get() as usize)
		// 	.expect("Allocator ID out of range");

		// if allocator.ref_count() != 1 {
		// 	warn!("Attempted to deregister allocator that is still in use");
		// 	return;
		// }

		// Deregister the allocator from the global list
		STATE.registered_allocators_repr[id.get() as usize].store(ptr::null_mut(), Ordering::Release);
	}

	pub fn memory_owner<'a>(&'a self, page: NonNull<u8>) -> impl CoreAllocator {
		let page_index = page.addr().get() >> MIB_BIT_SHIFT;
		assert!(page_index < ALLOCATOR_MAP_SIZE, "Pointer out of range");

		let allocator_id = STATE.allocator_map.lock()[page_index]
			.expect("Pointer not owned by any allocator")
			.get() as usize;

		// self.registered_allocators.lock()
		// 	.get(allocator_id as usize)
		// 	.expect("Allocator not found for pointer")

		let allocator = NonNull::new(STATE.registered_allocators_repr[allocator_id].load(Ordering::Acquire))
			.expect("Allocator not found for pointer");
		unsafe { AllocatorImplRef::<'a>::from_non_null(allocator) }
	}

	fn register_memory_owner(&self, info: &AllocationInfo, allocator_id: AllocatorId) {
		let page_index = info.ptr.addr().get() >> MIB_BIT_SHIFT;
		assert!(page_index < ALLOCATOR_MAP_SIZE, "Pointer out of range");

		let page_count = info.size >> MIB_BIT_SHIFT;
		let mut map = STATE.allocator_map.lock();
		for page in map.iter_mut().skip(page_index).take(page_count) {
			assert!(page.is_none(), "Page already owned by another allocator");
			*page = Some(allocator_id);
		}
	}

	fn deregister_memory_owner(&self, info: &AllocationInfo) {
		let page_index = info.ptr.addr().get() >> MIB_BIT_SHIFT;
		assert!(page_index < ALLOCATOR_MAP_SIZE, "Pointer out of range");

		let page_count = info.size >> MIB_BIT_SHIFT;
		let mut map = STATE.allocator_map.lock();
		for page in map.iter_mut().skip(page_index).take(page_count) {
			*page = None;
		}
	}
}

impl Default for MemoryCoordinator {
	fn default() -> Self { Self::new() }
}

unsafe impl std::alloc::GlobalAlloc for MemoryCoordinator {
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		match self.active_allocator().allocate(layout) {
			Ok(ptr) => ptr.as_ptr().cast(),
			Err(_) => self.oom(None, layout, self.active_allocator()),
		}
	}

	unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
		match self.active_allocator().allocate_zeroed(layout) {
			Ok(ptr) => ptr.as_ptr() as *mut u8,
			Err(_) => self.oom(None, layout, self.active_allocator()),
		}
	}

	unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
		let Some(ptr) = NonNull::new(ptr) else { return ptr::null_mut() };

		match unsafe {
			self.active_allocator()
				.reallocate(ptr, layout, Layout::from_size_align_unchecked(new_size, layout.align()))
		} {
			Ok(new_ptr) => new_ptr.as_ptr() as *mut u8,
			Err(_) => self.oom(Some(ptr), layout, self.active_allocator()),
		}
	}

	unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
		unsafe { self.active_allocator().deallocate(NonNull::new(ptr).unwrap(), layout) }
	}
}

pub struct PlatformPageAllocator {
	imp: saga_alloc::allocator::page::PlatformPageAllocator,
}

impl PlatformPageAllocator {
	pub fn new() -> Self {
		Self {
			imp: saga_alloc::allocator::page::PlatformPageAllocator::new(),
		}
	}
}

impl PlatformPageAllocator {
	#[inline(always)]
	pub fn page_size(&self) -> usize { PAGE_SIZE }
}

impl PlatformPageAllocator {
	pub fn request_pages(
		&self,
		owner: &dyn Allocator,
		layout: Layout,
		memory_location: MemoryPool,
	) -> Result<Allocation, AllocError> {
		unsafe { self.imp.request_pages(layout, memory_location) }
	}

	pub fn release_pages(&self, allocation: Allocation) {
		let info = allocation.info();

		// Release pages here
		unsafe {
			self.imp.deallocate(
				info.ptr.cast(),
				Layout::from_size_align_unchecked(info.size, PAGE_ALIGNMENT),
			)
		};

		let start_page_index = info.ptr.addr().get() >> MIB_BIT_SHIFT;
		assert!(start_page_index < ALLOCATOR_MAP_SIZE, "Pointer out of range");

		let page_count = info.size >> MIB_BIT_SHIFT;
		let mut map = STATE.allocator_map.lock();
		for page in map.iter_mut().skip(start_page_index).take(page_count) {
			*page = None;
		}
	}

	pub fn request_virtual_pages(
		&self,
		owner: &dyn Allocator,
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

bitflags::bitflags! {
	/// Memory allocation types
	#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
	pub struct VirtualAllocType: u8 {
		const COMMIT = 1 << 0;
		const RESERVE = 1 << 1;
	}
}

static CATEGORY_ID_ALLOCATOR: AtomicU32 = AtomicU32::new(1);

// https://github.com/id-Software/DOOM-3-BFG/blob/1caba1979589971b5ed44e315d9ead30b278d8b4/neo/idlib/sys/sys_alloc_tags.h
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RawCategory {
	id: u16,
}

impl RawCategory {
	pub const DEFAULT: Self = Self::GENERAL;
	pub const GENERAL: Self = unsafe { Self::from_id(0) };

	pub fn new() -> Self {
		let id = CATEGORY_ID_ALLOCATOR.fetch_add(1, Ordering::Relaxed);
		if id == (u16::MAX as u32 + 1) {
			panic!("Too many categories allocated");
		}

		unsafe { Self::from_id(id as u16) }
	}

	pub const unsafe fn from_id(id: u16) -> Self { RawCategory { id } }

	pub fn guard(&self) -> CategoryGuard { CategoryGuard::new(*self) }
}

pub struct Category<'a> {
	name: &'a str,
	raw: RawCategory,
}

impl<'a> Category<'a> {
	pub const DEFAULT: Self = Self::GENERAL;
	pub const GENERAL: Self = unsafe { Self::new_unchecked("general", RawCategory::GENERAL) };

	pub fn new(name: &'a str) -> Self {
		Self {
			name,
			raw: RawCategory::new(),
		}
	}

	pub const unsafe fn new_unchecked(name: &'a str, raw: RawCategory) -> Self { Self { name, raw } }

	pub fn category(&self) -> RawCategory { self.raw }

	pub fn guard(&self) -> CategoryGuard { CategoryGuard::new(self.raw) }
}

pub struct CategoryGuard<'a> {
	prev: RawCategory,
	_marker: PhantomData<&'a Category<'a>>,
}

impl CategoryGuard<'_> {
	pub fn new(category: RawCategory) -> Self {
		Self {
			prev: ACTIVE_CATEGORY.replace(category),
			_marker: PhantomData,
		}
	}
}

impl Drop for CategoryGuard<'_> {
	fn drop(&mut self) { ACTIVE_CATEGORY.set(self.prev); }
}

pub struct AllocatorGuard {
	prev: Option<AllocatorId>,
}

impl AllocatorGuard {
	pub fn new(allocator: AllocatorId) -> Self {
		Self {
			prev: ACTIVE_ALLOCATOR.replace(Some(allocator)),
		}
	}
}

impl Drop for AllocatorGuard {
	fn drop(&mut self) { ACTIVE_ALLOCATOR.set(self.prev); }
}

#[derive(Debug)]
pub struct DispatchAllocator {
	bucket_allocator: BucketAllocator,
	heap_allocator: HeapAllocator,
	page_allocator: PageAllocator,
}

impl DispatchAllocator {
	#[inline(always)]
	fn allocator(&self, layout: Layout) -> &dyn CoreAllocator {
		const KB_1: usize = Bytes::KiB(1).as_bytes();
		const KB_64: usize = Bytes::KiB(64).as_bytes();
		// TODO: Take alignment into account
		let layout = layout.pad_to_align();
		match (layout.size(), layout.align()) {
			(0..KB_1, _) => &self.bucket_allocator,
			(KB_1..KB_64, _) => &self.heap_allocator,
			(_, _) => &self.page_allocator,
		}
	}
}

unsafe impl CoreAllocator for DispatchAllocator {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocator(layout).allocate(layout) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.allocator(layout).allocate_zeroed(layout)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		unsafe { self.allocator(layout).deallocate(ptr, layout) }
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.allocator(layout).reallocate(ptr, layout, new_layout) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.allocator(old_layout).reallocate_zeroed(ptr, old_layout, new_layout) }
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.allocator(layout).resize(ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.allocator(layout).resize_zeroed(ptr, layout, new_size) }
	}
}

#[derive(Debug)]
pub struct PageAllocator {
	page_layout: Layout,
}

impl PageAllocator {
	pub fn new() -> Self {
		Self {
			page_layout: Layout::from_size_align(PAGE_SIZE, PAGE_ALIGNMENT).unwrap(),
		}
	}
}

unsafe impl CoreAllocator for PageAllocator {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		// Allocate memory here
		Err(AllocError)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		// Deallocate memory here
	}
}

// region: Heap Allocator

#[derive(Debug)]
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
#[derive(Debug)]
pub struct HeapAllocator<A = Global> {
	// free: RefCell<intrusive_collections::RBTree<HeapAllocationAdapter>>,
	// recently_freed: RefCell<FixedVec<NonNull<HeapAllocation>, 64>>,
	state: Mutex<HeapAllocatorState>,
	alloc: A,
}

static_assertions::assert_impl_all!(HeapAllocator: Send, Sync);

// SAFETY: If the allocator is thread safe (i.e the memory is not thread local) and the CoreAllocatortrait safety guarantees are upheld
// than the NonNull pointers are thread safe
unsafe impl<A: CoreAllocator + Send> Send for HeapAllocator<A> {}
unsafe impl<A: CoreAllocator + Sync> Sync for HeapAllocator<A> {}

impl<A> HeapAllocator<A> {
	pub fn new() -> Self
	where
		A: Default,
	{
		Self::new_in(A::default())
	}

	pub fn new_in(alloc: A) -> Self {
		Self {
			// free: intrusive_collections::RBTree::new(HeapAllocationAdapter::new()),
			// recently_freed: RefCell::new(FixedVec::new()),
			state: Mutex::new(HeapAllocatorState {
				free_list: intrusive_collections::RBTree::new(HeapAllocationAdapter::NEW),
				recently_freed: FixedVec::new(),
			}),
			alloc,
		}
	}
}

impl<A: CoreAllocator> HeapAllocator<A> {
	pub fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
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

		let mut state = self.state.lock().unwrap();
		let mut cursor = state.free_list.upper_bound_mut(intrusive_collections::Bound::Included(&unsafe {
			(*allocation.as_ptr()).layout
		}));

		if let Some(node) = cursor.get() {
			info!("Found a free block for allocation: {:#?}", node.layout);
			// We found a free block that is larger than the requested layout
			if unsafe { *allocation.as_ptr() }.layout().size() >= allocation_layout.layout.size() {
				// Remove the allocation from the free list
				cursor.remove();
				// Return the pointer to the allocated memory
				return Ok(unsafe { ptr.byte_add(allocation_layout.data_offset) });
			}
		}

		Ok(unsafe { ptr.byte_add(allocation_layout.data_offset) })
	}
}

unsafe impl<A: CoreAllocator> CoreAllocator for HeapAllocator<A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let shifted_ptr = unsafe { ptr.byte_sub(size_of::<HeapAllocation>()).cast::<HeapAllocation>() };

		let mut state = self.state.lock().unwrap();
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

use intrusive_collections::{RBTreeLink, UnsafeRef, intrusive_adapter};

#[derive(Debug, Clone)]
struct HeapAllocation {
	link: intrusive_collections::RBTreeLink,
	layout: (usize, Alignment),
}

impl HeapAllocation {
	pub fn layout(&self) -> Layout {
		unsafe { Layout::from_size_align_unchecked(self.layout.0, self.layout.1.as_usize()) }
	}
}

intrusive_adapter!(
	HeapAllocationAdapter = intrusive_collections::UnsafeRef<HeapAllocation> : HeapAllocation {
		link: intrusive_collections::RBTreeLink
	}
);

impl<'a> intrusive_collections::KeyAdapter<'a> for HeapAllocationAdapter {
	type Key = (usize, Alignment);

	fn get_key(&self, allocation: &'a HeapAllocation) -> Self::Key { allocation.layout }
}

// endregion: Heap Allocator

// region: Bucket Allocator

type PerBucketAllocator<A> = PoolAllocator<ExponentialGrowth, A>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BucketAllocatorDescriptor {
	min_size: usize,
	max_size: usize,
}

/// Handles smaller allocations < 1KiB.
/// Uses a log2 based bucket sizing scheme.
/// Each bucket manages its own memory pages.
pub struct BucketAllocator<A: CoreAllocator = Global> {
	min_size: usize,
	max_size: usize,
	// 64 is already a lot of buckets (covers 1 byte to 4 Exabytes)
	// On average people use 8-16 buckets, maybe we can reduce this to 32
	buckets: [MaybeUninit<PerBucketAllocator<A>>; 64],
}

// region: Constructors

impl<A: CoreAllocator> BucketAllocator<A> {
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

		Self {
			min_size: desc.min_size,
			max_size: desc.max_size,
			buckets: core::array::from_fn(|i| match i < bucket_count {
				true => {
					let size = bucket_index_to_size(i, desc.min_size);
					MaybeUninit::new(PoolAllocator::new_in(
						unsafe { Layout::from_size_align_unchecked(size, size) },
						Default::default(),
						alloc.clone(),
					))
				},
				false => MaybeUninit::uninit(),
			}),
		}
	}

	pub fn bucket_count(&self) -> usize { ((self.max_size - self.min_size) + 1).trailing_zeros() as usize }

	pub fn buckets(&self) -> &[PerBucketAllocator<A>] {
		unsafe { core::mem::transmute(&self.buckets[..self.bucket_count()]) }
	}
}

// endregion: Constructors

impl<A: CoreAllocator> BucketAllocator<A> {
	pub fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		// TODO: We need to handle alignment here
		// - Option 1: We either let the bucket handle the alignment and if it can't we try to allocate from a bucket
		//   for a bigger size. This also means each bucket needs to keep track how much padding each allocation has.
		// - Option 2: We pad the layout right here and allocate from the bucket that fits the padded size.
		// 	 Since the alignment of the block is either higher or equal to the alignment of the layout we can just return the pointer

		// Went with Option 2: We are going to take the easy route and always pad the layout so we
		// immediately allocate from the bucket that fits the padded size.
		let bucket_index = size_to_bucket_index(layout.pad_to_align().size(), self.min_size);
		if bucket_index >= self.buckets().len() {
			trace!("Requested allocation {layout:#?} is too large (max: {:#?})", unsafe {
				Layout::from_size_align_unchecked(self.max_size, self.max_size)
			});

			// Too large for our buckets, allocate directly
			return Err(AllocError);
		}

		trace!("Trying to allocate from bucket {bucket_index}: {layout:#?}");

		match zeroed {
			true => self.buckets()[bucket_index].allocate_zeroed(layout),
			false => self.buckets()[bucket_index].allocate(layout),
		}

		// Option 1:
		// match result {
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
	}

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
				if new_bucket_index >= self.buckets().len() {
					warn!("Pointer {ptr:p} cannot be grown to {new_layout:#?}");
					return Err(AllocError);
				}

				trace!("Growing bucket {new_bucket_index} for pointer {ptr:p} to {new_layout:#?}");
				match zeroed {
					true => unsafe { self.buckets()[new_bucket_index].grow_zeroed(ptr, old_layout, new_layout) },
					false => unsafe { self.buckets()[new_bucket_index].grow(ptr, old_layout, new_layout) },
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
		if old_bucket_index >= self.buckets().len() {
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
					true => unsafe { self.buckets()[old_bucket_index].grow_zeroed_in_place(ptr, layout, new_size) },
					false => unsafe { self.buckets()[old_bucket_index].grow_in_place(ptr, layout, new_size) },
				}
			},
			(old, new) if old > new => {
				// We can shrink the allocation in the same bucket
				trace!("Shrinking bucket {old} to {new} for pointer {ptr:p}");
				unsafe { self.buckets()[old_bucket_index].shrink_in_place(ptr, layout, new_size) }
			},
			_ => Err(AllocError),
		}
		.map_err(|_| AllocatorError::OutOfMemory)
	}
}

unsafe impl<A: CoreAllocator> CoreAllocator for BucketAllocator<A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, true) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let bucket_index = size_to_bucket_index(layout.pad_to_align().size(), self.min_size);
		if bucket_index < self.buckets().len() {
			// Not owned by us
			warn!("Pointer {ptr:p} with layout {layout:#?} was not allocated by this allocator");
			return;
		}

		unsafe { self.buckets()[bucket_index].deallocate(ptr, layout) };
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, false) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		unsafe { self.reallocate(ptr, old_layout, new_layout, true) }
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size, false) }.map_err(|_| AllocError)
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size, true) }.map_err(|_| AllocError)
	}
}

impl<A: CoreAllocator + Debug> Debug for BucketAllocator<A> {
	fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("BucketAllocatorDescriptor")
			.field("min_size", &self.min_size)
			.field("max_size", &self.max_size)
			.field("buckets", &self.buckets())
			.finish()
	}
}

fn size_to_bucket_index(size: usize, min_size: usize) -> usize {
	let log2 = size.next_power_of_two().trailing_zeros() as usize;
	log2.saturating_sub(min_size)
}

fn bucket_index_to_size(index: usize, min_size: usize) -> usize { 1 << (index + min_size) }

// endregion: Bucket Allocator

#[derive(Debug, PartialEq, Eq)]
struct AllocatorStack {
	allocator: Option<AllocatorId>,
	category: RawCategory,
}

impl AllocatorStack {
	const fn default() -> Self {
		Self {
			allocator: None, // Default to first allocator
			category: Category::DEFAULT.raw,
		}
	}
}

// enum VirtualRequest<'a> {
// 	Reserve {
// 		size: usize,
// 		offset: usize,
// 	},
// 	Commit {
// 		info: &'a AllocationInfoInner,
// 		size: usize,
// 		offset: usize,
// 	},
// 	Decommit {
// 		info: &'a AllocationInfoInner,
// 		size: usize,
// 		offset: usize,
// 	},
// }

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

	pub fn downcast_ref<A: CoreAllocator + 'static>(&self) -> Option<&A> {
		AllocatorRepr::<A>::downcast_ref(self.0.cast())
	}

	pub fn downcast_mut<A: CoreAllocator + 'static>(&mut self) -> Option<&mut A> {
		AllocatorRepr::<A>::downcast_mut(self.0.cast())
	}
}

unsafe impl CoreAllocator for AllocatorImplRef<'_> {
	#[inline(always)]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let alloc = unsafe { self.0.as_ref().vtable.allocate };
		unsafe { alloc(NonNull::from(&self.0.as_ref().vtable), layout, false) }
	}

	#[inline(always)]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let alloc = unsafe { self.0.as_ref().vtable.allocate };
		unsafe { alloc(NonNull::from(&self.0.as_ref().vtable), layout, true) }
	}

	#[inline(always)]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let deallocate = unsafe { self.0.as_ref().vtable.deallocate };
		unsafe { deallocate(NonNull::from(&self.0.as_ref().vtable), ptr, layout) }
	}

	#[inline(always)]
	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		let reallocate = unsafe { self.0.as_ref().vtable.reallocate };
		unsafe {
			reallocate(
				NonNull::from(&self.0.as_ref().vtable),
				ptr,
				old_layout,
				new_layout,
				false,
			)
		}
	}

	#[inline(always)]
	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		let reallocate = unsafe { self.0.as_ref().vtable.reallocate };
		unsafe {
			reallocate(
				NonNull::from(&self.0.as_ref().vtable),
				ptr,
				old_layout,
				new_layout,
				true,
			)
		}
	}

	#[inline(always)]
	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		let resize = unsafe { self.0.as_ref().vtable.resize };
		unsafe { resize(NonNull::from(&self.0.as_ref().vtable), ptr, layout, new_size, false) }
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

impl<A: CoreAllocator + 'static> AllocatorRepr<A> {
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
		use saga_core::alloc::Allocator;

		#[inline(always)]
		unsafe fn allocate<A: Allocator>(
			alloc: NonNull<AllocatorVTable>,
			layout: Layout,
			zeroed: bool,
		) -> Result<NonNull<[u8]>, AllocError> {
			let repr = unsafe { alloc.cast::<AllocatorRepr<A>>().as_ref() };
			match zeroed {
				true => repr.alloc.allocate_zeroed(layout),
				false => repr.alloc.allocate(layout),
			}
		}

		#[inline(always)]
		unsafe fn allocate_zeroed<A: Allocator>(
			alloc: NonNull<AllocatorVTable>,
			layout: Layout,
		) -> Result<NonNull<[u8]>, AllocError> {
			let repr = unsafe { alloc.cast::<AllocatorRepr<A>>().as_ref() };
			repr.alloc.allocate_zeroed(layout)
		}

		#[inline(always)]
		unsafe fn deallocate<A: Allocator>(handle: NonNull<AllocatorVTable>, ptr: NonNull<u8>, layout: Layout) {
			let repr = unsafe { handle.cast::<AllocatorRepr<A>>().as_ref() };
			unsafe { repr.alloc.deallocate(ptr, layout) }
		}

		#[inline(always)]
		unsafe fn reallocate<A: Allocator>(
			alloc: NonNull<AllocatorVTable>,
			ptr: NonNull<u8>,
			old_layout: Layout,
			new_layout: Layout,
			zeroed: bool,
		) -> Result<NonNull<[u8]>, AllocError> {
			let repr = unsafe { alloc.cast::<AllocatorRepr<A>>().as_ref() };
			match zeroed {
				true => unsafe { repr.alloc.reallocate_zeroed(ptr, old_layout, new_layout) },
				false => unsafe { repr.alloc.reallocate(ptr, old_layout, new_layout) },
			}
		}

		#[inline(always)]
		unsafe fn resize<A: Allocator>(
			handle: NonNull<AllocatorVTable>,
			ptr: NonNull<u8>,
			layout: Layout,
			new_size: NonZero<usize>,
			zeroed: bool,
		) -> Result<(), AllocError> {
			let repr = unsafe { handle.cast::<AllocatorRepr<A>>().as_ref() };
			match zeroed {
				true => unsafe { repr.alloc.resize_zeroed(ptr, layout, new_size) },
				false => unsafe { repr.alloc.resize(ptr, layout, new_size) },
			}
		}

		AllocatorVTable {
			allocate: allocate::<A>,
			reallocate: reallocate::<A>,
			deallocate: deallocate::<A>,
			resize: resize::<A>,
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

mod tracker {
	use saga_core::panic::Location;

	use saga_core::alloc::MemoryPool;

	use super::RawCategory;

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
	pub enum UnpackedTrackerId {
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

	#[cfg(test)]
	mod tests {
		use bit_struct::{u3, u20};
		use deku::{DekuContainerRead, DekuContainerWrite};

		use super::*;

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
}

#[cfg(test)]
mod tests {
	use saga_alloc::allocator::{
		Allocator,
		AllocatorExt,
		tagged_frame::{DEFAULT_CPU_BLOCK_SIZE, TaggedFrameAllocatorDescriptor, TaggedFrameHeap},
	};

	use bit_struct::{u3, u20};

	use super::*;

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
		test_log::env_logger::builder()
			.filter_level(log::LevelFilter::Trace)
			.init();

		let bucket = BucketAllocator::<Global>::new(BucketAllocatorDescriptor {
			min_size: 1,
			max_size: Bytes::KiB(1).as_bytes(),
		});

		let transform = bucket.allocate_boxed(Vec3::default()).unwrap();
		assert!(Box::as_ptr(&transform).is_aligned());

		let transform = bucket.allocate_boxed(Vec3A::default()).unwrap();
		assert!(Box::as_ptr(&transform).is_aligned());
	}
}
