use saga_core::{
	alloc::Layout,
	cell::Cell,
	mem::ManuallyDrop,
	ptr::{self, NonNull},
};

use saga_core::{
	alloc::{AllocError, Allocator},
	mem::Alignment,
};

use crate::{
	Resettable,
	SizedTypeProperties,
	allocator::{
		AffixAllocator,
		affix::AffixPolicy,
		calc_padding_with_header,
		strategy::free_list::strategies::{FreeListLink, LinkedListNode},
	},
};

pub type RedblackTreeFreeListAllocator<A> = FreeListAllocator<A, strategies::RedBlackTree>;
pub type LinkedListTreeFreeListAllocator<A> = FreeListAllocator<A, strategies::LinkedList>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum PlacementPolicy {
	FindFirst,
	FindBest,
}

#[derive(Debug)]
pub struct FreeListAllocator<A: Allocator, S = strategies::LinkedList> {
	data: NonNull<Entry>,
	capacity: usize,
	used: Cell<usize>,
	inner: LinkedListImpl<A>,
	list: S,
}

unsafe impl<A: Allocator> Allocator for FreeListAllocator<A, strategies::LinkedList> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		let layout = unsafe {
			Layout::from_size_align_unchecked(
				layout.size().max(LinkedListNode::SIZE),
				layout.align().max(LinkedListNode::ALIGNMENT.as_usize()),
			)
		};

		self.inner.allocate(layout)
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let layout = unsafe {
			Layout::from_size_align_unchecked(
				layout.size().max(LinkedListNode::SIZE),
				layout.align().max(LinkedListNode::ALIGNMENT.as_usize()),
			)
		};

		let allocation = unsafe { Allocation::from_ptr(ptr) };
		let header = unsafe { allocation.as_ref() }.header;

		// self.list.add()
		let block_size = header.block_size + header.padding;
		let free_node = {
			allocation
				.cast::<LinkedListNode>()
				.write(LinkedListNode { block_size, next: None });
			allocation.cast::<LinkedListNode>()
		};

		let mut it = self.list.state.head.get();
		let mut prev: FreeListLink = None;
		while let Some(node_ptr) = it {
			if ptr.addr().get() < node_ptr.addr().get() {
				self.list
					.state
					.head
					.set(free_list_node_insert(self.list.state.head.get(), prev, free_node));

				break;
			}

			prev = Some(node_ptr);
			it = unsafe { node_ptr.as_ref() }.next;
		}

		self.used.set(self.used.get() - block_size);
	}
}

impl<A: Allocator + Resettable> Resettable for FreeListAllocator<A, strategies::LinkedList> {
	fn reset(&mut self, mode: crate::allocator::ResetMode) -> Result<(), crate::allocator::Unsupported> {
		self.inner.reset(mode)
	}

	unsafe fn reset_unchecked(&self, mode: crate::allocator::ResetMode) -> Result<(), crate::allocator::Unsupported> {
		self.used.set(0);

		unsafe {
			self.data.write(Entry {
				node: LinkedListNode {
					block_size: self.capacity,
					next: None,
				},
			});
		}

		self.list.reset(Some(self.data.cast::<LinkedListNode>()));
	}
}

union Entry {
	node: LinkedListNode,
	data: ManuallyDrop<Allocation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(C)]
struct Allocation {
	header: Header,
	data: [u8; 0],
}

impl Allocation {
	pub const unsafe fn from_ptr(ptr: NonNull<u8>) -> NonNull<Self> {
		unsafe { NonNull::new_unchecked(ptr.as_ptr().sub(core::mem::size_of::<Header>()).cast::<Self>()) }
	}
}

#[derive(Debug)]
struct LinkedListImpl<A: Allocator> {
	data: NonNull<Entry>,
	capacity: usize,
	policy: PlacementPolicy,

	state: LinkedListImplState,

	parent: A,
}

impl<A: Allocator> LinkedListImpl<A> {
	pub fn from_buffer_in(data: NonNull<u8>, len: usize, parent: A) -> Self {
		Self {
			data: data.cast::<Entry>(),
			capacity: len,
			state: LinkedListImplState {
				head: Cell::new(None),
				used: Cell::new(0),
			},
			policy: PlacementPolicy::FindFirst,
			parent,
		}
	}

	// Iterates the list and finds the first free block with enough space
	fn find_first(&self, layout: Layout) -> Result<(NonNull<LinkedListNode>, usize, FreeListLink), AllocError> {
		let mut padding = 0;
		let mut prev: FreeListLink = None;
		let mut it = self.state.head.get();

		while let Some(node_ptr) = it {
			let node = unsafe { node_ptr.as_ref() };
			padding = calc_padding_with_header(node_ptr.addr().get(), Alignment::from_layout(&layout), Header::SIZE);

			// Simple check: does this block have enough space?
			let required_size = layout.size() + padding;
			if node.block_size >= required_size {
				break;
			}

			prev = Some(NonNull::from(node));
			it = node.next;
		}

		match it {
			Some(node) => Ok((node, padding, prev)),
			None => Err(AllocError),
		}
	}

	// This iterates the entire list to find the best fit
	// O(n)
	fn find_best(&self, layout: Layout) -> Result<(NonNull<LinkedListNode>, usize, FreeListLink), AllocError> {
		let mut padding = 0;
		let mut prev = None;
		let mut it = self.state.head.get();

		let mut best = None;
		let mut smallest_diff = usize::MAX;

		while let Some(node_ptr) = it {
			let node = unsafe { node_ptr.as_ref() };

			padding = calc_padding_with_header(node_ptr.addr().get(), Alignment::from_layout(&layout), Header::SIZE);

			let required_size = layout.size() + padding;
			if node.block_size >= required_size && (node.block_size - required_size < smallest_diff) {
				smallest_diff = node.block_size - required_size;

				best = Some(NonNull::from(node));
			}

			prev = Some(NonNull::from(node));
			it = node.next;
		}

		match best {
			Some(best) => Ok((best, padding, prev)),
			None => Err(AllocError),
		}
	}
}

unsafe impl<A: Allocator> Allocator for LinkedListImpl<A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		// Try to find a free block
		let (node, padding, prev_node) = match self.policy {
			PlacementPolicy::FindFirst => self.find_first(layout),
			PlacementPolicy::FindBest => self.find_best(layout),
		}?;

		let node_ref = unsafe { node.as_ref() };

		let alignment_padding = padding - Header::SIZE;
		let required_size = layout.size() + padding;
		let remaining = node_ref.block_size - required_size;

		// If there's leftover space, split the block
		if remaining > 0 {
			let new_node = unsafe { node.byte_add(required_size).cast::<LinkedListNode>() };

			unsafe {
				new_node.write(LinkedListNode {
					block_size: remaining,
					next: node_ref.next,
				})
			};

			self.state
				.head
				.set(free_list_node_insert(self.state.head.get(), prev_node, new_node))
		}

		// Remove the allocated node from the free list
		self.state
			.head
			.set(free_list_node_remove(self.state.head.get(), prev_node, node));

		let header = unsafe { node.byte_add(alignment_padding).cast::<Header>() };
		unsafe {
			header.write(Header {
				block_size: required_size,
				padding: alignment_padding,
			})
		};

		self.state.used.set(self.state.used.get() + required_size);

		// Return the raw block pointer - AffixAllocator will add the header
		Ok(NonNull::slice_from_raw_parts(
			unsafe { header.add(1) }.cast::<u8>(),
			layout.size(),
		))
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		// debug_assert!(self.list_strategy.contains(&ptr));

		// Free_List_Allocation_Header *header;
		// Free_List_Node *free_node;
		// Free_List_Node *node;
		// Free_List_Node *prev_node = NULL;

		// if (ptr == NULL) {
		//     return;
		// }
	}
}

impl<A: Allocator> Resettable for LinkedListImpl<A> {
	unsafe fn reset_unchecked(&self, mode: crate::allocator::ResetMode) -> Result<(), crate::allocator::Unsupported> {
		self.state.used.set(0);

		unsafe {
			self.data.write(Entry {
				node: LinkedListNode {
					block_size: self.capacity,
					next: None,
				},
			});
		}

		self.state.head.set(Some(self.data.cast::<LinkedListNode>()));
	}
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LinkedListImplState {
	head: Cell<FreeListLink>,
	used: Cell<usize>,
}

fn free_list_node_insert(
	phead: FreeListLink,
	prev_node: FreeListLink,
	mut new_node: NonNull<LinkedListNode>,
) -> FreeListLink {
	let new_node = unsafe { new_node.as_mut() };
	match prev_node {
		None => match phead {
			Some(head) => {
				new_node.next = phead;
				phead
			},
			None => Some(NonNull::from(&mut *new_node)),
		},
		Some(mut prev_node) => {
			match unsafe { prev_node.as_ref() }.next {
				Some(next_node) => {
					new_node.next = unsafe { prev_node.as_ref() }.next;
					unsafe { prev_node.as_mut().next = Some(NonNull::from(&mut *new_node)) };
				},
				None => {
					unsafe { prev_node.as_mut().next = Some(NonNull::from(&mut *new_node)) };
					new_node.next = None;
				},
			}

			phead
		},
	}
}

fn free_list_node_remove(
	phead: FreeListLink,
	prev_node: FreeListLink,
	del_node: NonNull<LinkedListNode>,
) -> FreeListLink {
	match prev_node {
		Some(mut prev_node) => {
			unsafe { prev_node.as_mut().next = del_node.as_ref().next };
			phead
		},
		None => unsafe { del_node.as_ref().next },
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Header {
	block_size: usize,
	padding: usize,
}

#[derive(Debug)]
struct FreeListPolicy<A> {
	data: NonNull<Entry>,
	capacity: usize,

	used: Cell<usize>,

	head: Cell<FreeListLink>,
	_marker: core::marker::PhantomData<A>,
}

impl<A> Resettable for FreeListPolicy<A> {
	unsafe fn reset_unchecked(&self, mode: crate::allocator::ResetMode) -> Result<(), crate::allocator::Unsupported> {
		self.used.set(0);

		unsafe {
			self.data.write(Entry {
				node: LinkedListNode {
					block_size: self.capacity,
					next: None,
				},
			});
		}

		self.head.set(Some(self.data.cast::<LinkedListNode>()));
	}
}

impl<A: Allocator> AffixPolicy for FreeListPolicy<A> {
	type Parent = LinkedListImpl<A>;

	type Header = Header;
	type Footer = ();

	fn create_header(&self, parent: &Self::Parent, ptr: NonNull<u8>, layout: Layout) -> Self::Header {
		Header {
			block_size: layout.size(),
			padding: 0,
		}
	}

	fn create_footer(&self, parent: &Self::Parent, ptr: NonNull<u8>, layout: Layout) -> Self::Footer {}
}

union HeaderEntry {
	node: LinkedListNode,
	data: ManuallyDrop<Allocation>,
}

pub trait Strategy: sealed::Sealed {}

pub mod strategies {
	use saga_core::{cell::Cell, ptr::NonNull};

	use super::PlacementPolicy;

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub struct LinkedList {
		policy: PlacementPolicy,
		pub state: LinkedListState,
	}

	impl LinkedList {
		pub fn reset(&self, head: FreeListLink) { self.state.head.set(head); }
	}

	#[derive(Debug, Clone, PartialEq, Eq)]
	pub struct LinkedListState {
		pub head: Cell<FreeListLink>,
	}

	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub struct LinkedListNode {
		pub block_size: usize,
		pub next: FreeListLink,
	}

	pub type FreeListLink = Option<NonNull<LinkedListNode>>;

	pub struct BinarySearchTree;
}

mod sealed {
	use super::*;

	pub trait Sealed {}

	impl Sealed for strategies::LinkedList {}
	impl Sealed for strategies::BinarySearchTree {}
}
