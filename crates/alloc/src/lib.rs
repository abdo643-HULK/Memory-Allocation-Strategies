//! Why we allocate from bottom to top: https://fitzgeraldnick.com/2019/11/01/always-bump-downwards.html
//!
//! Other resources on the topic:
//! C/C++:
//! - https://github.com/id-Software/DOOM-3-BFG/blob/master/neo/idlib/Heap.h
//! - https://github.com/id-Software/DOOM-3-BFG/blob/master/neo/idlib/Heap.cpp
//! - https://stoyannk.wordpress.com/2015/05/31/temporary-allocations-in-c/
//! - https://web.archive.org/web/20190719084243/http://www.swedishcoding.com/2008/08/31/are-we-out-of-memory/
//! - https://jdelezenne.github.io/Codex/Core/Allocators
//! - Ginger Bill Blog: https://www.gingerbill.org/series/memory-allocation-strategies/
//! 	- https://www.gingerbill.org/article/2019/02/01/memory-allocation-strategies-001/
//! 	- https://www.gingerbill.org/article/2019/02/08/memory-allocation-strategies-002/
//! 	- https://www.gingerbill.org/article/2019/02/15/memory-allocation-strategies-003/
//! 	- https://www.gingerbill.org/article/2019/02/16/memory-allocation-strategies-004/
//! 	- https://www.gingerbill.org/article/2021/11/30/memory-allocation-strategies-005/
//! 	- https://www.gingerbill.org/article/2021/12/02/memory-allocation-strategies-006/
//! - https://github.com/mtrebi/memory-allocators
//!
//!
//!
//! On Windows, the Visual Studio debug heap marks memory with specific pattern values
//! - 0xCCCCCCCC: uninitialized stack memory
//! - 0xCDCDCDCD: uninitialized heap memory
//! - 0xDDDDDDDD: freed heap memory
//! - 0xFEEEFEEE: freed heap memory (overrides 0xDDDDDDDD sometimes)

#![allow(
	redundant_semicolons,
	unused_macros,
	unused_macro_rules,
	clippy::doc_markdown,
	clippy::module_name_repetitions,
	clippy::must_use_candidate,
	clippy::option_if_let_else,
	clippy::redundant_else,
	clippy::manual_map,
	clippy::missing_safety_doc,
	clippy::missing_errors_doc,
	unused_imports,
	unused_variables,
	unsafe_op_in_unsafe_fn
)]
#![cfg_attr(
	not(test),
	deny(
		// clippy::all,
		// clippy::as_conversions,
		clippy::float_arithmetic,
		// clippy::arithmetic_side_effects,
		// clippy::missing_inline_in_public_items
	)
)]
// #![cfg_attr(all(not(feature = "std"), not(test)), no_std)]
#![no_std]

#[doc(hidden)]
pub extern crate alloc;

#[cfg(any(feature = "std", test))]
#[macro_use]
extern crate std;

mod macros;
mod util;

#[cfg(test)]
mod test_utils;

pub mod allocator;
pub mod borrow;
pub mod boxed;
pub mod collections;
pub mod fmt;
pub mod memory_coordinator;
pub mod rc;
pub mod slice;
pub mod str;
pub mod string;
pub mod sync;

use saga_core::{
	alloc::Layout,
	cell::{Cell, UnsafeCell},
	fmt::Debug,
	marker::PhantomPinned,
	mem::{MaybeUninit, needs_drop},
	ptr::{self, NonNull},
};

use saga_core::{
	log,
	mem::{Alignment, Bytes},
};
use saga_sync::atomic::{AtomicUsize, Ordering};

#[doc(hidden)]
pub use alloc as core_alloc;

pub use crate::{
	allocator::{AllocError, AllocResult, Allocator, Empty as EmptyAllocator, Global, Owning, Resettable, Usage},
	collections::{FixedVec, Vec, vec},
	memory_coordinator::MemoryCoordinator,
};

pub fn handle_alloc_error(layout: Layout) -> ! {
	log::error!(
		"memory allocation of {} bytes with alignment {} failed",
		layout.size(),
		layout.align()
	);

	#[cfg(feature = "alloc")]
	::alloc::alloc::handle_alloc_error(layout);

	#[cfg(not(feature = "alloc"))]
	panic!("memory allocation error: {:?}", layout)
}

pub trait TypeProperties {
	const NEEDS_DROP: bool = needs_drop::<Self>();

	#[doc(hidden)]
	const IS_TRIVIAL: bool = !Self::NEEDS_DROP;
}

impl<T: ?Sized> TypeProperties for T {}

pub trait SizedTypeProperties: TypeProperties + Sized {
	const LAYOUT: Layout = Layout::new::<Self>();

	const SIZE: usize = Self::LAYOUT.size();

	const ALIGNMENT: Alignment = Alignment::from_layout(&Self::LAYOUT);

	/// `true` if this type requires no storage.
	/// `false` if its [size](size_of) is greater than zero.
	///
	/// # Examples
	///
	/// ```
	/// use SizedTypeProperties;
	///
	/// fn do_something_with<T>() {
	///     if T::IS_ZST {
	///         // ... special approach ...
	///     } else {
	///         // ... the normal thing ...
	///     }
	/// }
	///
	/// struct MyUnit;
	/// assert!(MyUnit::IS_ZST);
	///
	/// // For negative checks, consider using UFCS to emphasize the negation
	/// assert!(!<i32>::IS_ZST);
	/// // As it can sometimes hide in the type otherwise
	/// assert!(!String::IS_ZST);
	/// ```
	#[doc(hidden)]
	const IS_ZST: bool = Self::SIZE == 0;

	#[doc(hidden)]
	const IS_TRIVIAL_ZST: bool = Self::IS_ZST && !Self::NEEDS_DROP;
}

impl<T> SizedTypeProperties for T {}

// pub type FixedVec<'a, T, const SIZE: usize, P = fixed_policies::Local> =
// 	Vec<T, &'a allocator::FixedAllocator<T, SIZE, P>>;

// pub const fn vec_with_local_fixed_allocator<const SIZE: usize, T>() -> FixedVec<T, SIZE> {
// 	crate::collections::Vec::new_in(&allocator::FixedAllocator::with_policy(fixed_policies::Local::new()))
// }

// pub const fn vec_with_thread_safe_fixed_allocator<const SIZE: usize, T>(
// ) -> FixedVec<T, SIZE, fixed_policies::ThreadSafe> {
// 	crate::collections::Vec::new_in(&allocator::FixedAllocator::with_policy(
// 		fixed_policies::ThreadSafe::new(),
// 	))
// }

// region: Capacity

pub trait Capacity: Copy {
	const DEFAULT: Self;

	fn as_usize(&self) -> usize;
	fn from_usize(value: usize) -> Self;

	#[inline]
	fn into_usize(self) -> usize { self.as_usize() }
}

impl Capacity for u8 {
	const DEFAULT: Self = 0;

	fn as_usize(&self) -> usize { *self as usize }

	fn from_usize(value: usize) -> Self { value as u8 }
}

impl Capacity for u16 {
	const DEFAULT: Self = 0;

	fn as_usize(&self) -> usize { *self as usize }

	fn from_usize(value: usize) -> Self { value as u16 }
}

impl Capacity for u32 {
	const DEFAULT: Self = 0;

	fn as_usize(&self) -> usize { *self as usize }

	fn from_usize(value: usize) -> Self { value as u32 }
}

impl Capacity for u64 {
	const DEFAULT: Self = 0;

	fn as_usize(&self) -> usize { *self as usize }

	fn from_usize(value: usize) -> Self { value as u64 }
}

impl Capacity for usize {
	const DEFAULT: Self = 0;

	fn as_usize(&self) -> usize { *self }

	fn from_usize(value: usize) -> Self { value }
}

// endregion: Capacity

pub struct DefaultAllocator;

unsafe impl Allocator for DefaultAllocator {
	fn allocate(&self, _layout: Layout) -> Result<NonNull<[u8]>, AllocError> { todo!() }

	unsafe fn deallocate(&self, _ptr: NonNull<u8>, _layout: Layout) { todo!() }
}

// region: SimpleAllocator (rust GlobalAlloc example)

pub static SIMPLE_ALLOCATOR: SimpleArena = SimpleArena::new();

const ARENA_SIZE: usize = Bytes::KiB(128).as_bytes();
const MAX_SUPPORTED_ALIGN: usize = 4096;

#[repr(C, align(4096))] // 4096 == MAX_SUPPORTED_ALIGN
pub struct SimpleArena {
	arena: UnsafeCell<[u8; ARENA_SIZE]>,
	remaining: AtomicUsize, // we allocate from the top, counting down
}

impl SimpleArena {
	pub const DANGLING_VALUE: u8 = 0x55;
}

impl SimpleArena {
	pub const fn new() -> Self {
		Self {
			arena: UnsafeCell::new([Self::DANGLING_VALUE; ARENA_SIZE]),
			remaining: AtomicUsize::new(ARENA_SIZE),
		}
	}
}

unsafe impl Sync for SimpleArena {}

impl Default for SimpleArena {
	fn default() -> Self { Self::new() }
}

unsafe impl Allocator for SimpleArena {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let size = layout.size();
		let align = layout.align();

		// `Layout` contract forbids making a `Layout` with align=0, or align not power of 2.
		// So we can safely use a mask to ensure alignment without worrying about UB.
		let align_mask_to_round_down = !(align - 1);

		if align > MAX_SUPPORTED_ALIGN {
			return Err(AllocError);
		}

		let mut allocated = 0;
		let update_routine = |mut remaining| {
			if size > remaining {
				return None;
			}

			remaining -= size;
			remaining &= align_mask_to_round_down;
			allocated = remaining;
			Some(remaining)
		};
		match self
			.remaining
			.fetch_update(Ordering::SeqCst, Ordering::SeqCst, update_routine)
			.is_err()
		{
			true => Err(AllocError),
			false => Ok(NonNull::slice_from_raw_parts(
				unsafe { NonNull::new_unchecked(self.arena.get().cast::<u8>().add(allocated)) },
				size,
			)),
		}
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let _ptr = ptr.as_ptr();
		let _layout = layout;
	}
}

// endregion: SimpleAllocator

#[derive(Debug)]
pub struct InlineAllocator<T, const N: usize, Cap: Capacity = u32> {
	buffer: UnsafeCell<[MaybeUninit<T>; N]>,
	len: Cell<Cap>,
	_pin: PhantomPinned,
}

impl<T: Debug, Cap: Capacity, const N: usize> InlineAllocator<T, N, Cap> {
	const ELEMENT_LAYOUT: Layout = Layout::new::<T>();
	const ELEMENT_SIZE: usize = Self::ELEMENT_LAYOUT.size();

	pub const fn new() -> Self {
		Self {
			buffer: UnsafeCell::new(unsafe { MaybeUninit::uninit().assume_init() }),
			len: Cell::new(Cap::DEFAULT),
			_pin: PhantomPinned,
		}
	}

	pub fn len(&self) -> usize { self.len.get().as_usize() }

	pub fn is_empty(&self) -> bool { self.len() == 0 }

	pub fn capacity(&self) -> usize { N }

	pub fn byte_capacity(&self) -> usize { N * Self::ELEMENT_SIZE }

	pub fn as_ptr(&self) -> *const MaybeUninit<T> { self.buffer.get().cast() }

	pub fn in_range(&self, ptr: *const u8) -> bool {
		let start = self.buffer.get().cast::<u8>();
		let end = unsafe { start.add(N * Self::ELEMENT_SIZE) };
		ptr >= start && ptr < end
	}
}

impl<T: Debug, Cap: Capacity, const N: usize> Clone for InlineAllocator<T, N, Cap> {
	fn clone(&self) -> Self { Self::new() }
}

unsafe impl<T: Debug, Cap: Capacity, const N: usize> Allocator for core::pin::Pin<&InlineAllocator<T, N, Cap>> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let alloc_len = layout.size() / InlineAllocator::<T, N, Cap>::ELEMENT_SIZE;

		if layout != Layout::array::<T>(alloc_len).unwrap() {
			return Err(AllocError);
		}

		// capacity check
		let new_len = self.len() + alloc_len;
		if new_len > N {
			return Err(AllocError);
		}

		let old_len = self.len.replace(Cap::from_usize(new_len)).as_usize();
		Ok(NonNull::slice_from_raw_parts(
			unsafe {
				NonNull::new_unchecked(
					self.buffer
						.get()
						.cast::<u8>()
						.add(old_len * InlineAllocator::<T, N, Cap>::ELEMENT_SIZE),
				)
			},
			layout.size(),
		))
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		debug_assert!(self.in_range(ptr.as_ptr()), "Pointer does not belong to this allocator");
		let len_to_dealloc = layout.size() / InlineAllocator::<T, N, Cap>::ELEMENT_SIZE;
		self.len.set(Cap::from_usize(self.len() - len_to_dealloc));
	}

	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		debug_assert!(
			new_layout.size() >= old_layout.size(),
			"`new_layout.size()` must be greater than or equal to `old_layout.size()`"
		);

		let _ptr = ptr;
		let new_len = new_layout.size() / InlineAllocator::<T, N, Cap>::ELEMENT_SIZE;
		if new_len > N {
			return Err(AllocError);
		}

		// let old_len = old_layout.size() / InlineAllocator::<T, N, Cap>::ELEMENT_SIZE;
		// self.len.set(Cap::from_usize(new_len));

		let _old_len = self.len.replace(Cap::from_usize(new_len));

		Ok(unsafe {
			NonNull::new_unchecked(ptr::slice_from_raw_parts_mut(
				self.buffer.get().cast(),
				new_len * InlineAllocator::<T, N, Cap>::ELEMENT_SIZE,
			))
		})
	}

	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		let _ptr = ptr;
		let _old_layout = old_layout;

		self.len.set(Cap::from_usize(
			new_layout.size() / InlineAllocator::<T, N, Cap>::ELEMENT_SIZE,
		));

		Ok(NonNull::new_unchecked(ptr::slice_from_raw_parts_mut(
			self.buffer.get().cast(),
			new_layout.size(),
		)))
	}
}

impl<T: Debug, Cap: Capacity, const N: usize> Default for InlineAllocator<T, N, Cap> {
	#[inline]
	fn default() -> Self { Self::new() }
}

unsafe impl<T: Debug, Cap: Capacity, const N: usize> Allocator for core::pin::Pin<&mut InlineAllocator<T, N, Cap>> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.as_ref().allocate(layout) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		self.as_ref().allocate_zeroed(layout)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { self.as_ref().deallocate(ptr, layout) }

	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		self.as_ref().resize(ptr, layout, new_size)
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: core::num::NonZero<usize>,
	) -> Result<(), AllocError> {
		self.as_ref().resize_zeroed(ptr, layout, new_size)
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.as_ref().reallocate(ptr, old_layout, new_layout)
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		self.as_ref().reallocate_zeroed(ptr, old_layout, new_layout)
	}
}

#[track_caller]
#[inline(always)]
#[doc(alias = "assert_unchecked")]
const unsafe fn assume(v: bool) {
	if !v {
		#[cfg(debug_assertions)]
		core::unreachable!();

		#[cfg(not(debug_assertions))]
		core::hint::unreachable_unchecked();
	}
}

mod embedded_free_list {
	use saga_core::{
		alloc::Layout,
		cell::Cell,
		fmt::Debug,
		marker::PhantomData,
		mem::{ManuallyDrop, MaybeUninit},
		ptr::NonNull,
	};

	use saga_core::{cmp::usize, num::NonMax};

	use crate::{
		SizedTypeProperties,
		boxed::{self, Box},
	};

	#[derive(Debug)]
	pub struct RawEmbeddedFreeList {
		head: Cell<Option<NonNull<RawFreeNode>>>,
		nodes: NonNull<RawFreeListEntry>,
		cap: usize,
		pub data_layout: Layout,
	}

	impl RawEmbeddedFreeList {
		/// # Safety
		///
		/// The caller must ensure that the `storage` is big enough to hold `cap` elements of type `T` or `RawFreeNode`.
		pub const unsafe fn of<T>(ptr: NonNull<RawFreeListEntry>, cap: usize) -> Self { Self::new(ptr, cap, T::LAYOUT) }

		pub const unsafe fn new(ptr: NonNull<RawFreeListEntry>, cap: usize, data_layout: Layout) -> Self {
			let layout = Layout::from_size_align_unchecked(
				usize::max(data_layout.size(), FreeNode::SIZE),
				usize::max(data_layout.align(), FreeNode::ALIGNMENT.as_usize()),
			);

			let mut i = cap.saturating_sub(1);
			loop {
				if i == 0 {
					break;
				}

				let node = ptr.byte_add(i * layout.size());
				node.write(RawFreeListEntry {
					free: match i == cap - 1 {
						true => RawFreeNode::link(None),
						false => RawFreeNode::link(Some(ptr.byte_add((i + 1) * layout.size()))),
					},
				});

				i -= 1;
			}

			Self {
				nodes: ptr,
				cap,
				data_layout,
				head: Cell::new(Some(unsafe {
					NonNull::new_unchecked((&raw const (*ptr.as_ptr()).free).cast_mut())
				})),
			}
		}

		pub const fn capacity(&self) -> usize { self.cap }

		pub const fn byte_size(&self) -> usize { usize::max(self.data_layout.size(), FreeNode::SIZE) * self.cap }

		pub unsafe fn add(&self, index: usize) {
			debug_assert!(index < self.cap, "Index out of bounds: {}", index);

			let next = RawFreeNode { next: self.head.get() };

			let node = self
				.nodes
				.cast::<RawFreeListEntry>()
				.byte_add(index * usize::max(self.data_layout.size(), FreeNode::SIZE));

			node.write(RawFreeListEntry { free: next });

			self.head.set(Some(unsafe {
				NonNull::new_unchecked((&raw const (node.as_ref().free)).cast_mut())
			}));
		}

		pub unsafe fn add_raw(&self, node: NonNull<RawFreeListEntry>) {
			debug_assert!(node.addr() >= self.nodes.addr(), "Pointer out of bounds: {:p}", node);
			debug_assert!(
				node.addr().get() < self.nodes.addr().get() + self.byte_size(),
				"Pointer out of bounds: {:p}",
				node
			);

			node.write(RawFreeListEntry {
				free: RawFreeNode { next: self.head.get() },
			});

			self.head.set(Some(unsafe {
				NonNull::new_unchecked((&raw const (node.as_ref().free)).cast_mut())
			}));
		}

		pub unsafe fn pop(&self) -> Option<NonNull<[u8]>> {
			let free = self.head.get()?;
			self.head.set(unsafe { *free.as_ptr() }.next);
			Some(NonNull::slice_from_raw_parts(
				free.cast::<u8>(),
				usize::max(self.data_layout.size(), FreeNode::SIZE),
			))
		}

		pub unsafe fn clear(&mut self) { self.head.set(None); }
	}

	#[derive(Clone, Copy)]
	pub union RawFreeListEntry {
		occupied: [MaybeUninit<u8>; 0],
		free: RawFreeNode,
	}

	static_assertions::assert_eq_size!(RawFreeListEntry, RawFreeNode);
	static_assertions::assert_eq_align!(RawFreeListEntry, RawFreeNode);

	#[derive(Debug, Clone, Copy)]
	pub struct RawFreeNode {
		pub next: Option<NonNull<RawFreeNode>>,
	}

	impl RawFreeNode {
		#[inline(always)]
		pub const fn link(next: Option<NonNull<RawFreeListEntry>>) -> Self {
			Self {
				next: match next {
					None => None,
					Some(next) => Some(unsafe { NonNull::new_unchecked((&raw const (next.as_ref().free)).cast_mut()) }),
				},
			}
		}
	}

	#[derive(Debug, Default, Clone, PartialEq, Eq)]
	pub struct EmbeddedFreeList<T> {
		head: Cell<Option<WeakIndex<FreeNode>>>,
		_marker: core::marker::PhantomData<T>,
	}

	static_assertions::assert_not_impl_all!(EmbeddedFreeList<u8>: Send, Sync);

	impl<T> EmbeddedFreeList<T> {
		pub const fn new() -> Self {
			const { assert!(T::SIZE >= Index::<FreeNode>::SIZE) };

			Self {
				head: Cell::new(None),
				_marker: PhantomData,
			}
		}

		pub fn add(&self, storage: &mut EmbeddedFreeListStorage<T>, node_idx: Index<T>) {
			let next = FreeNode::new(self.head.get());

			let node = &mut storage.pool[node_idx.get()];
			if core::mem::needs_drop::<T>() {
				unsafe { ManuallyDrop::drop(&mut node.storage.occupied) };
			}
			node.storage.free = next;

			self.head.set(Some(WeakIndex::new(unsafe {
				NonMax::<usize>::new_unchecked(node_idx.get())
			})));
		}

		pub fn add_mut(&mut self, storage: &mut EmbeddedFreeListStorage<T>, node_idx: Index<T>) {
			let next = FreeNode::new(self.head.get());

			let node: &mut EmbeddedFreeListEntry<T> = &mut storage.pool[node_idx.get()];
			if core::mem::needs_drop::<T>() {
				unsafe { ManuallyDrop::drop(&mut node.storage.occupied) };
			}
			node.storage.free = next;

			*self.head.get_mut() = Some(WeakIndex::new(unsafe {
				NonMax::<usize>::new_unchecked(node_idx.get())
			}));
		}

		pub fn pop(&self, storage: &mut EmbeddedFreeListStorage<T>) -> Option<Index<T>> {
			let index = self.head.get()?;

			{
				let node = unsafe { storage.pool.get_unchecked_mut(index.get()) };
				self.head.set(unsafe { node.storage.free }.next());
			}

			Some(Index::new(unsafe { NonMax::<usize>::new_unchecked(index.get()) }))
		}

		pub unsafe fn clear(&mut self) { self.head.set(None); }
	}

	impl<T> Drop for EmbeddedFreeList<T> {
		#[inline]
		fn drop(&mut self) { unsafe { self.clear() }; }
	}

	#[repr(transparent)]
	pub struct EmbeddedFreeListStorage<T> {
		pool: [EmbeddedFreeListEntry<T>],
	}

	impl<T> EmbeddedFreeListStorage<T> {
		pub fn new_in<A: super::Allocator>(len: usize, alloc: A) -> Box<Self, A> {
			let mut storage = Box::<[EmbeddedFreeListEntry<T>], A>::new_uninit_slice_in(len, alloc);
			storage.fill_with(|| MaybeUninit::new(EmbeddedFreeListEntry::free()));
			let (storage, alloc) = Box::into_non_null_with_allocator(storage);
			unsafe {
				Box::from_non_null_in(
					core::mem::transmute::<NonNull<[MaybeUninit<EmbeddedFreeListEntry<T>>]>, NonNull<Self>>(storage),
					alloc,
				)
			}
		}

		pub const fn from_raw_parts<'a>(data: NonNull<EmbeddedFreeListEntry<T>>, len: usize) -> &'a Self {
			// unsafe { &*(core::ptr::slice_from_raw_parts(data.as_ptr(), len) as *const Self) }
			unsafe { core::mem::transmute::<_, &Self>(core::slice::from_raw_parts(data.as_ptr(), len)) }
		}

		pub const fn from_raw_parts_mut<'a>(data: NonNull<EmbeddedFreeListEntry<T>>, len: usize) -> &'a mut Self {
			// unsafe { &mut *(core::ptr::slice_from_raw_parts_mut(data.as_ptr(), len) as *mut Self) }
			unsafe { core::mem::transmute::<_, &mut Self>(core::slice::from_raw_parts_mut(data.as_ptr(), len)) }
		}

		pub fn as_slice(&self) -> &[EmbeddedFreeListEntry<T>] { &self.pool }

		pub fn as_mut_slice(&mut self) -> &mut [EmbeddedFreeListEntry<T>] { &mut self.pool }

		pub fn get(&self, index: &Index<T>) -> &T { unsafe { &self.pool.get_unchecked(index.get()).storage.occupied } }

		pub fn get_mut(&mut self, index: &Index<T>) -> &mut T {
			unsafe { &mut self.pool.get_unchecked_mut(index.get()).storage.occupied }
		}
	}

	union EmbeddedFreeListEntryInner<T> {
		occupied: ManuallyDrop<T>,
		free: FreeNode,
	}

	pub struct EmbeddedFreeListEntry<T> {
		storage: EmbeddedFreeListEntryInner<T>,
	}

	impl<T> EmbeddedFreeListEntry<T> {
		pub const fn free() -> Self {
			Self {
				storage: EmbeddedFreeListEntryInner {
					free: FreeNode::new(None),
				},
			}
		}

		pub const fn new(value: T) -> Self {
			Self {
				storage: EmbeddedFreeListEntryInner {
					occupied: ManuallyDrop::new(value),
				},
			}
		}

		pub unsafe fn write(&mut self, value: T) -> Self {
			Self {
				storage: EmbeddedFreeListEntryInner {
					occupied: ManuallyDrop::new(value),
				},
			}
		}

		pub unsafe fn get(&self) -> &T { &self.storage.occupied }

		pub unsafe fn get_mut(&mut self) -> &mut T { &mut self.storage.occupied }

		const unsafe fn next(&self) -> Option<WeakIndex<FreeNode>> { self.storage.free.next() }
	}

	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
	struct FreeNode {
		next: Option<WeakIndex<FreeNode>>,
	}

	impl FreeNode {
		#[inline(always)]
		pub const fn new(next: Option<WeakIndex<FreeNode>>) -> Self { Self { next } }

		// pub const fn is_null(&self) -> bool { self.next.is_none() }

		pub const fn next(&self) -> Option<WeakIndex<FreeNode>> { self.next }

		// pub fn set_next(&mut self, next: Option<&mut FreeNode>) { self.next = next.map(NonNull::from); }

		// pub fn set_next_non_null(&mut self, next: Option<NonNull<FreeNode>>) { self.next = next; }
	}

	#[repr(transparent)]
	#[derive(Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
	pub struct Index<T> {
		index: WeakIndex<T>,
	}

	impl<T> Index<T> {
		pub const fn new(inner: NonMax<usize>) -> Self {
			Self {
				index: WeakIndex::new(inner),
			}
		}

		pub const fn into_inner(self) -> WeakIndex<T> { self.index }

		pub const fn get(&self) -> usize { self.index.get() }

		pub const fn get_non_max(&self) -> NonMax<usize> { self.index.value }
	}

	#[repr(transparent)]
	#[derive(Debug)]
	pub struct WeakIndex<T> {
		value: NonMax<usize>,
		_marker: core::marker::PhantomData<T>,
	}

	impl<T> WeakIndex<T> {
		pub const fn new(inner: NonMax<usize>) -> Self {
			Self {
				value: inner,
				_marker: core::marker::PhantomData,
			}
		}

		pub const fn get(&self) -> usize { self.value.get() }
	}

	impl<T> Copy for WeakIndex<T> {}

	impl<T> Clone for WeakIndex<T> {
		fn clone(&self) -> Self { *self }
	}

	impl<T> PartialEq for WeakIndex<T> {
		fn eq(&self, other: &Self) -> bool { self.value == other.value }
	}

	impl<T> Eq for WeakIndex<T> {}

	impl<T> PartialOrd for WeakIndex<T> {
		fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> { Some(self.cmp(other)) }
	}

	impl<T> Ord for WeakIndex<T> {
		fn cmp(&self, other: &Self) -> core::cmp::Ordering { self.value.cmp(&other.value) }
	}

	impl<T> core::hash::Hash for WeakIndex<T> {
		fn hash<H: core::hash::Hasher>(&self, state: &mut H) { self.value.hash(state) }
	}
}

#[cfg(test)]
mod test {
	use std::ops::Deref;

	use collections::Vec;
	use log::debug;
	use saga_core::mem;

	use crate::string::ToString;

	use super::{Allocator, *};

	#[repr(C, align(16))]
	#[derive(Debug, Clone, PartialEq)]
	struct Vec3([f32; 3]);

	impl Vec3 {
		pub fn new(value: impl Into<[f32; 3]>) -> Self { Self(value.into()) }

		#[allow(unused)]
		pub unsafe fn new_in(value: impl Into<[f32; 3]>, allocator: &impl Allocator) -> Result<&Self, AllocError> {
			Ok(unsafe { try_alloc!(allocator, Self(value.into()))?.as_ref() })
		}
	}

	impl Deref for Vec3 {
		type Target = [f32; 3];

		fn deref(&self) -> &Self::Target { &self.0 }
	}

	#[cfg(feature = "allocator_api")]
	#[cfg_attr(feature = "allocator_api", test)]
	fn test_inline_allocator() {
		use allocator_api2::vec::Vec;

		/// To allow inline allocations collections need to change their API to differentiate between a movable and non-movable allocator.
		/// For example, `Vec::with_capacity_in` needs to add Unpin bound to the allocator type.
		/// Other methods inlcude `Vec::into_raw_parts_with_alloc` `Vec::from_raw_parts_in`
		/// With the current API, all of the following methods would need `Unpin`:
		/// - `Vec::with_capacity_in`
		/// - `Vec::into_raw_parts_with_alloc`
		/// - `Vec::into_flattened`
		/// - `Vec::int_boxed_slice`
		// /// - `Vec::from_raw_parts_in`
		///
		/// - `RawVec::with_capacity_in`
		/// - `RawVec::with_capacity_zeroed_in`
		/// - `RawVec::into_box`
		// /// - `RawVec::from_raw_parts_in`

		const CAPACITY: usize = 10;
		// same as `Vec::with_capacity_in`
		let positions_alloc = InlineAllocator::<Vec3, CAPACITY>::new();
		// let positions_alloc = unsafe { core::pin::Pin::new_unchecked(&positions_alloc) };
		let positions_alloc = core::pin::pin!(positions_alloc);
		let mut positions = Vec::<Vec3, _>::new_in(positions_alloc.as_ref());
		// let positions_alloc = &positions_alloc;
		// let mut positions = Vec::<Vec3, _>::new_in(positions_alloc);
		positions.reserve_exact(5);

		positions.push(Vec3::new([1.0, 2.0, 3.0]));
		positions.push(Vec3::new([4.0, 5.0, 6.0]));
		positions.push(Vec3::new([7.0, 8.0, 9.0]));
		positions.push(Vec3::new([10.0, 11.0, 12.0]));
		positions.push(Vec3::new([13.0, 14.0, 15.0]));

		assert_eq!(positions.len(), 5);
		assert_eq!(positions.capacity(), 5);
		assert_eq!(
			positions,
			&[
				Vec3::new([1.0, 2.0, 3.0]),
				Vec3::new([4.0, 5.0, 6.0]),
				Vec3::new([7.0, 8.0, 9.0]),
				Vec3::new([10.0, 11.0, 12.0]),
				Vec3::new([13.0, 14.0, 15.0]),
			]
		);

		positions.push(Vec3::new([16.0, 17.0, 18.0]));
		assert_eq!(positions.as_mut_ptr(), positions_alloc.buffer.get().cast());

		assert_eq!(positions.len(), 6);
		assert_eq!(positions.capacity(), 10);
		assert_eq!(
			positions,
			&[
				Vec3::new([1.0, 2.0, 3.0]),
				Vec3::new([4.0, 5.0, 6.0]),
				Vec3::new([7.0, 8.0, 9.0]),
				Vec3::new([10.0, 11.0, 12.0]),
				Vec3::new([13.0, 14.0, 15.0]),
				Vec3::new([16.0, 17.0, 18.0]),
			]
		);
	}

	#[test]
	#[cfg_attr(target_family = "wasm", wasm_bindgen_test)]
	fn test() {
		let size = Bytes::KiB(6).as_bytes();
		let offset = 4100;
		let alignment = offset % mem::MIN_PAGE_SIZE.unwrap();
		let aligned_offset = offset - alignment;
		let memmap_aligned_len = size + alignment;

		let zig_aligned_len = mem::zig_align_forward(size, Alignment::new(mem::MIN_PAGE_SIZE.unwrap()).unwrap());

		println!("size: {}", size);
		println!("alignment: {}", alignment);
		println!("offset: {}", aligned_offset);
		println!("memmap_aligned_len: {}", memmap_aligned_len);
		println!("zig_aligned_len: {}", zig_aligned_len);
		// assert_eq!(memmap_aligned_len, zig_aligned_len);
	}

	// #[test]
	// fn test_storage() {
	// 	let bytes = Bytes::new(1024);
	// 	assert_eq!(bytes.as_bytes(), 1024);

	// 	let gb = Bytes::GiB(1);
	// 	assert_eq!(gb.as_bytes(), 1024 * 1024 * 1024);

	// 	let mb = Bytes::MiB(1);
	// 	assert_eq!(mb.as_bytes(), 1024 * 1024);

	// 	let kb = Bytes::KiB(1);
	// 	assert_eq!(kb.as_bytes(), 1024);

	// 	let gb = GiB::from_bytes(Bytes::new(1024 * 1024 * 1024));
	// 	assert_eq!(gb.as_ref().map(GiB::as_bytes), Ok(1024 * 1024 * 1024));

	// 	let gb = GiB::from_bytes(KiB(1024));
	// 	assert_eq!(gb.map(|gb| gb.as_bytes()), Err(Bytes(1024 * 1024)));
	// }

	#[test]
	fn simple_allocator_test() {
		let allocator = &SIMPLE_ALLOCATOR;

		let test = alloc_type!(allocator, Vec3).unwrap();
		let reference = unsafe { test.as_ref() };

		let dangling_float = f32::from_ne_bytes([SimpleArena::DANGLING_VALUE; core::mem::size_of::<f32>()]);
		assert_eq!(test.as_ptr() as usize % 16, 0);
		assert_eq!(*reference, Vec3::new([dangling_float; 3]));

		let test = unsafe { try_alloc!(allocator, [0.0f32; 4]).unwrap().as_ref() };
		assert_eq!(test.as_ptr() as usize % 4, 0);
		assert_eq!(test, &[0.0f32; 4]);

		let test = unsafe { try_alloc!(allocator, Vec3::new([1.0, 2.0, 3.0])).unwrap().as_ref() };
		assert_eq!(test.as_ptr() as usize % 16, 0);
		assert_eq!(test, &Vec3::new([1.0, 2.0, 3.0]));

		thread_local! {
			static TEST: Vec<Vec3> = const { Vec::new() };
		}
	}
}
