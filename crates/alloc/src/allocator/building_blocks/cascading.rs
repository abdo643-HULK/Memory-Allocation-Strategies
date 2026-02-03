use saga_core::{
	alloc::Layout,
	cell::Cell,
	mem::{self, ManuallyDrop},
	num::NonZero,
	ptr::NonNull,
};

use saga_core::alloc::{AllocError, Allocator};

use crate::{
	Global,
	Resettable,
	SizedTypeProperties,
	allocator::{AllocatorExt, Managed, Owning, ResetHint, policies::sealed},
	boxed::Box,
	stats_collector,
};

pub type AllocatorList<A, F = fn(Layout) -> A, Bookkeeping = Global> = Cascading<A, F, Bookkeeping>;

#[doc(alias = "AllocatorList")]
pub struct Cascading<A, F = fn(Layout) -> A, Bookkeeping: Allocator = Global> {
	factory: F,
	book_keeping_allocator: Bookkeeping,

	// allocators: Vec<Node<A>>,
	// Used allocators are stored at the front of the list, while unused allocators are at the end after the length.
	root: Cell<NodeLink<A>>,

	capacity: Cell<usize>,
	len: Cell<usize>,
}

impl<A, F, Bookkeeping: Allocator> Cascading<A, F, Bookkeeping> {
	pub fn new(factory: F) -> Self
	where
		Bookkeeping: Default,
	{
		Self::new_in(factory, Default::default())
	}

	pub const fn new_in(factory: F, book_keeping_allocator: Bookkeeping) -> Self {
		Self {
			factory,
			book_keeping_allocator,

			root: Cell::new(None),
			capacity: Cell::new(0),
			len: Cell::new(0),
		}
	}
}

impl<A, F, Bookkeeping: Allocator> Drop for Cascading<A, F, Bookkeeping> {
	fn drop(&mut self) {
		// Reset the allocator list to drop all allocators
		self.reset(ResetHint::Release);
	}
}

impl<A, F, Bookkeeping: Allocator> Cascading<A, F, Bookkeeping> {
	const OUROBOROS: bool = true;
	const NODE_LAYOUT: Layout = Layout::new::<Node<A>>();

	#[inline]
	pub const fn capacity(&self) -> usize { self.capacity.get() }

	#[inline]
	pub const fn len(&self) -> usize { self.len.get() }

	#[inline]
	pub const fn is_empty(&self) -> bool { self.len.get() == 0 }

	#[inline]
	pub unsafe fn set_len(&self, len: usize) { self.len.set(len); }

	pub fn reset(&mut self, mode: ResetHint) -> Result<(), crate::allocator::Unsupported> {
		match mode {
			ResetHint::Release => {
				let mut root = self.root.get();
				// Reset the root to None
				self.root.set(None);
				self.capacity.set(0);
				// SAFETY: We are resetting the root, so we can safely drop all nodes.
				unsafe { self.set_len(0) };

				// Drop and Deallocate all allocators
				while let Some(node) = root.map(|n| unsafe { Box::from_non_null_in(n, &self.book_keeping_allocator) }) {
					root = node.next.get();
				}
			},
			ResetHint::RetainWithCapacity(cap) => {
				if self.capacity.get() < cap.get() {
					// Capacity is already less than the requested capacity, nothing to do
					return Ok(());
				}

				// If the requested capacity is less than the current capacity, we need to drop some allocators
				let new_cap = cap.get();

				let mut root = self.root.get();
				// Reset the root to None
				self.root.set(None);
				// SAFETY: We are resetting the root, so we can safely drop all nodes.
				unsafe { self.set_len(0) };

				// Drop and Deallocate allocators until we reach the new capacity
				for _ in 0..(self.capacity.get() - new_cap) {
					let Some(node) = root.map(|n| unsafe { Box::from_non_null_in(n, &self.book_keeping_allocator) })
					else {
						break;
					};

					root = node.next.get();
				}

				self.root.set(root);
				self.capacity.set(new_cap);
			},
			// Retain the current capacity, but reset the length to 0
			ResetHint::RetainCapacity => {
				// SAFETY: Just reset the length to 0, no need to drop any allocators
				unsafe { self.set_len(0) };
			},
		}

		Ok(())
	}

	fn create_node(&self, layout: Layout) -> Result<&Node<A>, AllocError>
	where
		A: Allocator,
		F: Fn(Layout) -> A,
	{
		match Self::OUROBOROS {
			true => {
				// SAFETY: The layout that has been passed to us has to be valid already and rust's layout guarantees hold true for Node<A>.
				let allocator = (self.factory)(unsafe {
					Layout::from_size_align_unchecked(
						(Self::NODE_LAYOUT.size() + layout.size()).min(isize::MAX as usize),
						Self::NODE_LAYOUT.align().max(layout.align()),
					)
				});

				let mut node = allocator.allocate(Self::NODE_LAYOUT)?.cast::<Node<A>>();
				unsafe { node.write(Node::new(allocator)) };

				// let mut node = Box::<Node<A>, _>::new_uninit_in(&allocator);
				// node.write(Node::new(allocator));
				// let (mut node, alloc) = Box::into_non_null_with_allocator(node);

				// SAFETY: The node is now initialized and is currently owned by us so a `mut` reference can be used safely.
				let node = unsafe { node.as_mut() };
				// node.set_unused();
				node.next.set(self.root.get());

				self.root.set(Some(NonNull::from(&*node)));
				self.capacity.set(self.capacity.get() + 1);
				self.len.set(self.len.get() + 1);

				Ok(node)
			},
			false => {
				// let allocator = (self.factory)(layout);

				// let mut node = self.book_keeping_allocator.allocate(Node::<A>::LAYOUT)?.cast::<Node<A>>();
				// unsafe { node.write(Node::new((self.factory)(layout))) };
				unimplemented!("External bookkeeping allocator is not implemented yet")
			},
		}
	}
}

impl<A: Allocator, F: Fn(Layout) -> A, Bookkeeping: Allocator> Cascading<A, F, Bookkeeping> {
	fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		let mut prev = None;
		let mut current = self.root.get();

		while let Some(node_ptr) = current {
			let node = unsafe { node_ptr.as_ref() };
			let res = match zeroed {
				true => node.allocator.allocate_zeroed(layout),
				false => node.allocator.allocate(layout),
			};

			let Ok(res) = res else {
				prev = Some(node_ptr); // Move to the next node
				current = node.next.get(); // Move to the next node
				continue; // Allocation failed, try next node
			};

			// If the allocation was successful, we need to check if we need to move this node to the front
			if self.root.get() != Some(node_ptr) {
				// Move this node to the front of the list

				if let Some(prev) = prev {
					//  Update the previous node's next pointer
					unsafe { prev.as_ref().next.set(node.next.get()) };
				}

				node.next.set(self.root.get()); // Set the next pointer to the current root
				self.root.set(Some(node_ptr)); // Update the root to this node
			}

			return Ok(res);
		}

		// Add a new allocator
		let allocator = &self.create_node(layout)?.allocator;

		match zeroed {
			true => allocator.allocate_zeroed(layout),
			false => allocator.allocate(layout),
		}
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout)
	where
		A: Owning,
	{
		let mut prev = None;
		let mut current = self.root.get();

		while let Some(node_ptr) = current {
			let node = unsafe { node_ptr.as_ref() };

			if !node.allocator.owns(ptr, layout) {
				prev = Some(node_ptr); // Move to the next node
				current = node.next.get(); // Move to the next node
				continue; // Allocation failed, try next node
			}

			// SAFETY: We are deallocating a pointer that we own.
			unsafe { node.allocator.deallocate(ptr, layout) };

			if self.root.get() != Some(node_ptr) {
				// Move this node to the front of the list

				if let Some(prev) = prev {
					//  Update the previous node's next pointer
					unsafe { prev.as_ref().next.set(node.next.get()) };
				}

				node.next.set(self.root.get()); // Set the next pointer to the current root
				self.root.set(Some(node_ptr)); // Update the root to this node

				// SAFETY: We are moving the root pointer, so we can safely drop the old root.
				unsafe { self.set_len(self.len.get() - 1) };
			}
		}
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
		zeroed: bool,
	) -> Result<NonNull<[u8]>, AllocError>
	where
		A: Owning,
	{
		match NonZero::new(new_layout.size()) {
			// If the new size is zero, we can just deallocate the pointer
			None => {
				unsafe { self.deallocate(ptr, old_layout) };
				Ok(NonNull::slice_from_raw_parts(ptr, 0))
			},
			Some(_) => match self.find_owner(ptr, old_layout) {
				Some(Node { allocator, .. }) => match zeroed {
					true => unsafe { allocator.reallocate_zeroed(ptr, old_layout, new_layout) },
					false => unsafe { allocator.reallocate(ptr, old_layout, new_layout) },
				},
				None => match zeroed {
					true => unsafe { saga_core::alloc::reallocate::<true>(self, ptr, old_layout, new_layout) },
					false => unsafe { saga_core::alloc::reallocate::<false>(self, ptr, old_layout, new_layout) },
				},
			},
		}
	}

	unsafe fn resize(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
		zeroed: bool,
	) -> Result<(), AllocError>
	where
		A: Owning,
	{
		let mut current = self.root.get();

		while let Some(node_ptr) = current {
			let node = unsafe { node_ptr.as_ref() };
			match node.allocator.owns(ptr, layout) {
				true => {
					return match zeroed {
						true => unsafe { node.allocator.resize_zeroed(ptr, layout, new_size) },
						false => unsafe { node.allocator.resize(ptr, layout, new_size) },
					};
				},
				false => current = node.next.get(),
			}
		}

		Err(AllocError)
	}

	fn allocate_no_grow(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		let mut current = self.root.get();

		while let Some(node) = current.map(|n| unsafe { n.as_ref() }) {
			if let Ok(ptr) = match zeroed {
				true => node.allocator.allocate_zeroed(layout),
				false => node.allocator.allocate(layout),
			} {
				return Ok(ptr);
			}

			current = node.next.get();
		}

		Err(AllocError)
	}

	fn find_owner(&self, ptr: NonNull<u8>, layout: Layout) -> Option<&Node<A>>
	where
		A: Owning,
	{
		let mut current = self.root.get();

		while let Some(node) = current.map(|n| unsafe { n.as_ref() }) {
			if node.allocator.owns(ptr, layout) {
				return Some(node);
			}

			current = node.next.get();
		}

		None
	}
}

impl<A: Allocator + Default, Bookkeeping: Allocator + Default> Default for Cascading<A, fn(Layout) -> A, Bookkeeping> {
	fn default() -> Self { Self::new(|layout| A::default()) }
}

unsafe impl<A: Allocator + Owning, F: Fn(Layout) -> A, Bookkeeping: Allocator> Allocator
	for Cascading<A, F, Bookkeeping>
{
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, true) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { unsafe { self.deallocate(ptr, layout) }; }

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
		unsafe { self.resize(ptr, layout, new_size, false) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		unsafe { self.resize(ptr, layout, new_size, true) }
	}
}

unsafe impl<A: Owning + Managed, F: Fn(Layout) -> A, Bookkeeping: Allocator> Managed for Cascading<A, F, Bookkeeping> {}

impl<A: Resettable, F: Fn(Layout) -> A, Bookkeeping: Allocator> Resettable for Cascading<A, F, Bookkeeping> {
	fn reset(&mut self, mode: ResetHint) -> Result<(), crate::allocator::Unsupported> {
		// Reset all allocators in the list
		let mut current = self.root.get();

		while let Some(node_ptr) = current {
			let mut node = unsafe { node_ptr.read() };
			if node.unused() {
				continue;
			}

			node.allocator.reset(mode);

			current = node.next.get();
		}

		// Reset the allocator list itself
		self.reset(mode)
	}

	unsafe fn reset_unchecked(&self, mode: ResetHint) -> Result<(), crate::allocator::Unsupported> {
		// Reset all allocators in the list
		let mut current = self.root.get();

		while let Some(node_ptr) = current {
			let node = unsafe { node_ptr.as_ref() };
			unsafe { node.allocator.reset_unchecked(mode) }?;

			current = node.next.get();
		}

		todo!("implement reset_unchecked for AllocatorList");

		Ok(())
	}
}

impl<A: Owning, F, Bookkeeping: Allocator> Owning for Cascading<A, F, Bookkeeping> {
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool {
		let mut prev = None::<NonNull<Node<A>>>;
		let mut current = self.root.get();

		while let Some(node_ptr) = current {
			let node = unsafe { node_ptr.as_ref() };

			if node.allocator.owns(ptr, layout) {
				// Move the owner to front, speculating it'll be used
				if self.root.get() != Some(node_ptr) {
					if let Some(prev) = prev {
						// Update the previous node's next pointer
						unsafe { prev.as_ref().next.set(node.next.get()) };
					}

					node.next.set(self.root.get());
					self.root.set(Some(node_ptr));
				}

				return true;
			}

			prev = Some(node_ptr); // Move to the next node
			current = node.next.get(); // Move to the next node
		}

		false // Pointer not owned by any allocator in the list
	}
}

struct Node<A> {
	// Allocator in this node
	allocator: SAllocator<A>,
	next: Cell<Option<NonNull<Node<A>>>>,
}

impl<A> Node<A> {
	const fn new(allocator: A) -> Self {
		Self {
			allocator: SAllocator::new(allocator),
			next: Cell::new(None),
		}
	}

	// Is this node unused?
	fn unused(&self) -> bool {
		let Some(next) = self.next.get() else { return false };

		next == NonNull::from_ref(self)
	}

	fn set_unused(&mut self) {
		let ptr = Some(NonNull::from(&mut *self));
		self.next.set(ptr)
	}
}

stats_collector! {
	struct SAllocator<A> {
		track bytes_used,
	}
}

// type SAllocator<A> = StatsCollector<A, options::BytesUsed>;
type NodeLink<A> = Option<NonNull<Node<A>>>;

// - [X] allocate
// - [X] owns where A: OwningAllocator
// - [X] expand/resize where A: Allocator + OwningAllocator
// - [X] reallocate
// - [X] deallocate
// - [X] deallocateAll/reset where A: Allocator + OwningAllocator

trait BookkeepinPolicy: sealed::Sealed {
	const OUROBOROS: bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Inline;

impl sealed::Sealed for Inline {}
impl BookkeepinPolicy for Inline {
	const OUROBOROS: bool = true;
}

// Instead of a `External` struct, any allocator is just external
pub struct External<A: Allocator>(A);

impl<A: Allocator> sealed::Sealed for External<A> {}
impl<A: Allocator> BookkeepinPolicy for External<A> {
	const OUROBOROS: bool = false;
}
// impl<A: Allocator> crate::allocator::policies::sealed::Sealed for A {}

/// A macro to define a typestate enum with variants that can be used as types.
#[macro_export]
macro_rules! typestate {
    (
        $(#[$meta:meta])*
        $enum_vis:vis enum $name:ident: $repr:ty {
            $(
                $(#[$field_meta:meta])*
                $variant:ident = $value:expr
            ),* $(,)?
        }
    ) => {
		$(#[$meta])*
		$enum_vis struct $name($repr);
		// {
		// 	$(
		// 		$(#[$field_meta])*
		// 		$variant = $value
		// 	),*
		// }

		bitflags::bitflags! {
			// #[repr($repr)]
			impl $name: $repr {
				$(
					// $(#[$field_meta])*
					const $variant = $value;
				)*
			}
		}

		// Use https://doc.rust-lang.org/stable/unstable-book/language-features/macro-metavar-expr-concat.html#macro_metavar_expr_concat when it is stable
		// to generate a trait with the same name as the enum.
		pub trait Variant {
			const VALUE: $name;
		}

        $(
            $(#[$field_meta])*
            pub struct $variant;

			impl $variant {
				pub const VALUE: $name = $name::$variant;
				pub const fn value() -> $name {
					$name::$variant
				}
			}

			impl Variant for $variant {
				const VALUE: $name = $name::$variant;
			}

        )*
    };
}

#[cfg(test)]
mod tests {
	use saga_core::log::info;

	use crate::allocator::{Allocator, fixed_policies, strategy::fixed::FixedBufferAllocator};

	use super::*;

	#[test]
	fn test_arena_allocator() {
		test_log::env_logger::init();

		type ArenaAllocator<F> = Cascading<FixedBufferAllocator<Global, fixed_policies::Local>, F>;

		let mut allocator = ArenaAllocator::new({
			let capacity = Cell::new(0);
			move |layout: Layout| {
				let alloc = FixedBufferAllocator::<Global, fixed_policies::Local>::new({
					// The layout size might be larger than the current capacity, so we need to ensure that we allocate enough space.
					// For better performance, we use the next power of two.
					let cap = usize::next_power_of_two(capacity.get().max(layout.size()) * 2);
					info!(
						target: "ArenaAllocatorFactory",
						"Allocating new arena with capacity {} and alignment {}",
						cap,
						layout.align()
					);
					capacity.set(cap);
					cap
				})
				.unwrap();

				info!(
					target: "ArenaAllocatorFactory",
					"Created buffer allocator: {alloc:#?}",
				);

				alloc
			}
		});

		info!("Starting allocations");

		{
			let b1 = Allocator::allocate(&allocator, Layout::from_size_align(1024 * 8192, 1).unwrap());
			assert_eq!(b1.is_ok(), true, "Failed to allocate 8MB");
			let b2 = Allocator::allocate(&allocator, Layout::from_size_align(1024 * 10, 1).unwrap()).unwrap();
			assert_eq!(b2.len(), 1024 * 10, "Failed to allocate 10KB");
		}

		info!("Allocations done, resetting allocator");

		allocator.reset(ResetHint::Release);
	}
}

mod v1 {

	use saga_core::{
		alloc::Layout,
		cell::Cell,
		ptr::{self, NonNull},
	};

	use saga_core::alloc::{AllocError, Allocator};

	use crate::{Vec, boxed::Box};

	// #[macro_export]
	/// A macro to define a typestate enum with variants that can be used as types.
	macro_rules! typestate {
    (
        $(#[$meta:meta])*
        $enum_vis:vis enum $name:ident: $repr:ty {
            $(
                $(#[$field_meta:meta])*
                $variant:ident = $value:expr
            ),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[repr($repr)]
        $enum_vis enum $name {
            $(
                $(#[$field_meta])*
                $variant = $value
            ),*
        }

        $(
            $(#[$field_meta])*
            pub struct $variant;
            impl $variant {
                pub const VALUE: $name = $name::$variant;
                pub const fn value() -> $name {
                    $name::$variant
                }
            }
        )*
    };
}

	type SAllocator<A> = StatsCollector<A, options::BytesUsed>;
	type NodeLink<A> = Option<NonNull<Node<A>>>;

	#[doc(alias = "CascadingAllocator")]
	pub struct AllocatorList<A, F> {
		book_keeping_allocator: A,
		allocators: Vec<Node<A>>,
		root: Cell<NodeLink<A>>,
		factory: F,
		_marker: core::marker::PhantomData<A>,
	}

	impl<A, F: Fn(Layout) -> A> AllocatorList<A, F> {
		pub fn create_allocator(&self, layout: Layout) -> Result<NonNull<Node<A>>, AllocError> {
			let allocator = (self.factory)(layout);
			let node = Node {
				allocator: SAllocator {
					allocator,
					options: options::BytesUsed,
				},
				next: Cell::new(None),
			};

			Ok(NonNull::from(Box::leak(Box::new(node))))
		}

		pub fn add_allocator(&self, layout: Layout) -> Result<NonNull<Node<A>>, AllocError> {
			// void[] t = allocators;

			// static if (hasMember!(BookkeepingAllocator, "expand"))
			//     immutable bool expanded = bkalloc.expand(t, Node.sizeof);
			// else
			//     immutable bool expanded = false;
			// if (expanded)
			// {
			//     assert(t.length % Node.sizeof == 0);
			//     assert(t.ptr.alignedAt(Node.alignof));
			//     allocators = cast(Node[]) t;
			//     allocators[$ - 1].setUnused;
			// }
			// else
			// {
			//     // Could not expand, create a new block
			//     t = bkalloc.allocate((allocators.length + 1) * Node.sizeof);
			//     assert(t.length % Node.sizeof == 0);
			//     if (!t.ptr) return null;
			//     moveAllocators(t);
			// }

			// assert(allocators[$ - 1].unused);
			// auto newAlloc = SAllocator(make(atLeastBytes));
			// import core.stdc.string : memcpy;
			// memcpy(&allocators[$ - 1].a, &newAlloc, newAlloc.sizeof);
			// emplace(&newAlloc);

			// Creation succeeded, insert as root
			// if (allocators.length == 1)
			//     allocators[$ - 1].next = null;
			// else
			//     allocators[$ - 1].next = root;
			// assert(allocators[$ - 1].a.bytesUsed == 0);
			// root = &allocators[$ - 1];

			// return root;

			let node = self.create_allocator(layout)?;
			let current_root = self.root.get();

			if let Some(mut current_root_ptr) = current_root {
				let current_root_node = unsafe { current_root_ptr.as_mut() };
				if current_root_node.unused() {
					current_root_node.set_unused();
					return Ok(current_root_ptr);
				}
			}

			// self.allocators.push(Node {
			// 	allocator: SAllocator {
			// 		allocator: unsafe { node.as_ref().allocator.allocator.clone() },
			// 		options: options::BytesUsed,
			// 	},
			// 	next: Cell::new(current_root),
			// });

			self.root.set(Some(node));
			Ok(node)
		}
	}

	impl<A: Allocator, F: Fn(Layout) -> A> AllocatorList<A, F> {
		pub fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
			// let mut prev = self.root.as_ptr();
			// let mut n = unsafe { *prev };

			// while let Some(n_ptr) = n {
			// 	let node = unsafe { n_ptr.as_ref() };

			// 	let Ok(res) = node.allocator.allocate(layout) else {
			// 		prev = node.next.as_ptr(); // Save a reference of the current node's next pointer (which becomes the previous node)
			// 		n = unsafe { *prev }; // Move to the next node
			// 		continue;
			// 	};

			// 	if self.root.get() != n {
			// 		// Move this node to the front of the list
			// 		unsafe { *prev = node.next.get() }; // Update the previous node's next pointer
			// 		node.next.set(self.root.get()); // Set the next pointer to the current root
			// 		self.root.set(n); // Update the root to this node
			// 	}

			// 	return Ok(res);
			// }

			let mut prev = None;
			let mut current = self.root.get();

			while let Some(node_ptr) = current {
				let node = unsafe { node_ptr.as_ref() };
				let res = match zeroed {
					true => node.allocator.allocate_zeroed(layout),
					false => node.allocator.allocate(layout),
				};

				let Ok(res) = res else {
					prev = Some(node_ptr); // Move to the next node
					current = node.next.get(); // Move to the next node
					continue; // Allocation failed, try next node
				};

				// If the allocation was successful, we need to check if we need to move this node to the front
				if self.root.get() != Some(node_ptr) {
					// Move this node to the front of the list

					if let Some(prev) = prev {
						//  Update the previous node's next pointer
						unsafe { prev.as_ref().next.set(node.next.get()) };
					}

					node.next.set(self.root.get()); // Set the next pointer to the current root
					self.root.set(Some(node_ptr)); // Update the root to this node
				}

				return Ok(res);
			}

			// Add a new allocator
			if let Ok(a) = self.add_allocator(layout) {
				let result = unsafe { a.as_ref() }.allocator.allocate(layout);
				// assert(owns(result) == Ternary.yes || !result.ptr);
				return result;
			}

			Err(AllocError)
		}
	}

	struct Node<A> {
		// Allocator in this node
		allocator: SAllocator<A>,

		next: Cell<Option<NonNull<Node<A>>>>,
	}

	impl<A> Node<A> {
		// Is this node unused?
		fn unused(&self) -> bool {
			let Some(next) = self.next.get() else {
				return false;
			};

			next == NonNull::from(self)
		}

		fn set_unused(&mut self) {
			let ptr = Some(NonNull::from(&mut *self));
			self.next.set(ptr)
		}
	}

	pub struct StatsCollector<A, Options> {
		allocator: A,
		options: Options,
	}

	unsafe impl<A: Allocator, Options> Allocator for StatsCollector<A, Options> {
		fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { todo!() }

		unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { todo!() }
	}

	pub mod options {
		typestate! {
			/// Options for `StatsCollector`.
			/// Each enables one specific counter, statistic, or other piece of information.
			pub enum Options: u64 {
				/// Counts the number of calls to `owns`.
				CountOwns = 1 << Self::OPERATIONS,
				CountAllocate = 1 << (Self::OPERATIONS + 1),
				CountAllocateOk = 1 << (Self::OPERATIONS + 2),
				CountExpand = 1 << (Self::OPERATIONS + 3),
				CountExpandOk = 1 << (Self::OPERATIONS + 4),
				CountReallocate = 1 << (Self::OPERATIONS + 5),
				CountReallocateOk = 1 << (Self::OPERATIONS + 6),
				CountReallocateInPlace = 1 << (Self::OPERATIONS + 7),
				CountDeallocate = 1 << (Self::OPERATIONS + 8),
				CountAll = (1 << Self::LAST_OPERATION_SHIFT) - 1,
				/// Tracks bytes currently allocated by this allocator. This number goes up
				/// and down as memory is allocated and deallocated, and is zero if the
				/// allocator currently has no active allocation.
				BytesUsed = 1 << Self::BYTES,
				BytesAllocated = 1 << (Self::BYTES + 1),
				BytesExpanded = 1 << (Self::BYTES + 2),
				BytesContracted = 1 << (Self::BYTES + 3),
				BytesMoved = 1 << (Self::BYTES + 4),
				BytesNotMoved = 1 << (Self::BYTES + 5),
				BytesSlack = 1 << (Self::BYTES + 6),
				BytesHighTide = 1 << (Self::BYTES + 7),
				BytesAll = ((1 << (Self::LAST_BYTES_SHIFT + 1)) - 1) & !(Self::CountAll as u64),
				All = (1 << (Self::BYTES + 8)) - 1,
			}
		}

		impl Options {
			const OPERATIONS: u64 = 0;
			const LAST_OPERATION: u64 = Options::CountDeallocate as u64;
			const LAST_OPERATION_SHIFT: u64 = Self::LAST_OPERATION.trailing_zeros() as u64;
			const BYTES: u64 = Self::LAST_OPERATION_SHIFT + 1;
			const LAST_BYTES: u64 = Options::BytesHighTide as u64;
			const LAST_BYTES_SHIFT: u64 = Self::LAST_BYTES.trailing_zeros() as u64;
			const NUM_ALL: u64 = Options::CountAll as u64;
		}
	}
}
