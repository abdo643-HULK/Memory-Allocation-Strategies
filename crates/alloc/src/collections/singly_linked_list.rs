// https://gist.github.com/Darksonn/1567538f56af1a8038ecc3c664a42462

use saga_core::{
	cell::UnsafeCell,
	fmt,
	iter::FusedIterator,
	marker::{PhantomData, PhantomPinned},
	mem::ManuallyDrop,
	pin::Pin,
	ptr::{self, NonNull},
};

/// Defines how a type is tracked within a linked list.
///
/// In order to support storing a single type within multiple lists, accessing
/// the list Pointer is decoupled from the entry type.
///
/// # Safety
///
/// Implementations must guarantee that `Target` types are pinned in memory. In
/// other words, when a node is inserted, the value will not be moved as long as
/// it is stored in the list.
pub unsafe trait Link {
	/// Handle to the list entry.
	///
	/// This is usually a pointer-ish type.
	type Handle;

	/// Node type.
	type Target;

	/// Convert the handle to a raw pointer without consuming the handle.
	#[allow(clippy::wrong_self_convention)]
	fn as_raw(handle: &Self::Handle) -> NonNull<Self::Target>;

	/// Convert the raw pointer to a handle
	unsafe fn from_raw(ptr: NonNull<Self::Target>) -> Self::Handle;

	/// Return the Pointer for a node
	///
	/// # Safety
	///
	/// The resulting pointer should have the same tag in the stacked-borrows
	/// stack as the argument. In particular, the method may not create an
	/// intermediate reference in the process of creating the resulting raw
	/// pointer.
	unsafe fn pointer(target: NonNull<Self::Target>) -> NonNull<Pointer<Self::Target>>;
}

/// An intrusive linked list.
///
/// Currently, the list is not emptied on drop. It is the caller's
/// responsibility to ensure the list is empty before dropping it.
pub struct SinglyLinkedList<L, T> {
	/// Linked list head
	head: Option<NonNull<T>>,

	/// Node type marker.
	_marker: PhantomData<*const L>,
}

impl<L: Link> SinglyLinkedList<L, L::Target> {
	pub const fn new() -> Self {
		Self {
			head: None,
			_marker: PhantomData,
		}
	}

	/// Returns whether the linked list does not contain any node
	pub const fn is_empty(&self) -> bool { self.head.is_none() }

	pub fn head(&self) -> Option<L::Handle> { self.head.map(|head| unsafe { L::from_raw(head) }) }

	/// Insert a new node at the head.
	///
	/// # Arguments:
	///     new_node: Pointer to the new node to insert.
	///
	/// This function is safe because it doesn't own any nodes (eventhough memory leaks are considered memory safe)
	/// so if a node is added that is already in the list, links to other nodes will be lost but this is not a problem.
	/// Remove on the other hand is unsafe because it can be called with a node that is not in the list.
	#[doc(alias = "prepend")]
	pub fn push(&mut self, val: L::Handle) {
		// The value should not be dropped, it is being inserted into the list
		let val = ManuallyDrop::new(val);
		let ptr = L::as_raw(&val);

		assert!(self.head != Some(ptr));

		unsafe {
			L::pointer(ptr).as_mut().set_next(self.head);
			self.head = Some(ptr);
		}
	}

	/// Removes the last element from a list and returns it, or None if it is
	/// empty.
	pub fn pop(&mut self) -> Option<L::Handle> {
		let head = self.head?;
		unsafe {
			self.head = L::pointer(head).as_ref().next();

			// NOTE: Is this necessary? Should the user be able to acces the next node?
			L::pointer(head).as_mut().set_next(None);

			Some(L::from_raw(head))
		}
	}

	/// Removes the specified node from the list
	///
	/// This function is safe to call even with a node that is not in the list (which is not true for a doubly linked list)
	/// because we have to iterate over the list to find the previous node to connect to the next node.
	/// If the node is not in the list, we will reach the end of the list and return None.
	pub fn remove(&mut self, node: NonNull<L::Target>) -> Option<L::Handle> {
		unsafe {
			if self.head? == node {
				self.head = L::pointer(node).as_ref().next();
			} else {
				let mut current = self.head?;
				loop {
					// If we reach the end of the list, the node is not in the list and we return None
					let next = L::pointer(current).as_ref().next()?;
					if next == node {
						break;
					}
					current = next;
				}

				L::pointer(current).as_mut().set_next(L::pointer(node).as_ref().next());
			}

			L::pointer(node).as_mut().set_next(None);

			Some(L::from_raw(node))
		}
	}

	pub fn iter(&self) -> Iter<'_, L, L::Target> {
		Iter {
			head: self.head,
			_marker: PhantomData,
		}
	}

	pub fn iter_after(&self, node: &L::Handle) -> Iter<'_, L, L::Target> {
		Iter {
			head: unsafe { L::pointer(L::as_raw(node)).as_ref() }.next(),
			_marker: PhantomData,
		}
	}
}

unsafe impl<L: Link> Send for SinglyLinkedList<L, L::Target> where L::Target: Send {}
unsafe impl<L: Link> Sync for SinglyLinkedList<L, L::Target> where L::Target: Sync {}

impl<L: Link> fmt::Debug for SinglyLinkedList<L, L::Target> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("SinglyLinkedList").field("head", &self.head).finish()
	}
}

impl<L: Link> Default for SinglyLinkedList<L, L::Target> {
	fn default() -> Self { Self::new() }
}

impl<T: Link> SinglyLinkedList<T, T::Target> {
	pub fn for_each<F>(&mut self, mut f: F)
	where
		F: FnMut(&T::Handle),
	{
		let mut next = self.head;

		while let Some(curr) = next {
			unsafe {
				let handle = ManuallyDrop::new(T::from_raw(curr));
				f(&handle);
				next = T::pointer(curr).as_ref().next();
			}
		}
	}
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Node<T> {
	data: T,
	pointer: Pointer<Node<T>>,
	/// Should not be `Unpin`.
	_p: PhantomPinned,
}

impl<T> Node<T> {
	#[inline(always)]
	pub fn new(data: T) -> Self {
		Self {
			pointer: Pointer::new(),
			data,
			_p: PhantomPinned,
		}
	}

	#[inline(always)]
	pub const fn data(&self) -> &T { &self.data }
}

unsafe impl<'a, T> Link for &'a Node<T> {
	type Handle = Pin<&'a Node<T>>;
	type Target = Node<T>;

	fn as_raw(handle: &Pin<&'_ Node<T>>) -> NonNull<Node<T>> { NonNull::from(handle.get_ref()) }

	unsafe fn from_raw(ptr: NonNull<Node<T>>) -> Pin<&'a Node<T>> { unsafe { Pin::new_unchecked(ptr.as_ref()) } }

	unsafe fn pointer(target: NonNull<Node<T>>) -> NonNull<Pointer<Node<T>>> {
		NonNull::from(&unsafe { target.as_ref() }.pointer)
	}
}

pub struct Pointer<T> {
	inner: UnsafeCell<PointerInner<T>>,
}

impl<T> Pointer<T> {
	/// Create a new set of empty Pointer
	pub const fn new() -> Pointer<T> {
		Pointer {
			inner: UnsafeCell::new(PointerInner {
				next: None,
				_pin: PhantomPinned,
			}),
		}
	}

	pub fn has_next(&self) -> bool { unsafe { (*self.inner.get()).next.is_some() } }

	fn next(&self) -> Option<NonNull<T>> {
		// SAFETY: Field is accessed immutably through a reference.
		unsafe { ptr::addr_of!((*self.inner.get()).next).read() }
	}

	fn set_next(&mut self, value: Option<NonNull<T>>) {
		// SAFETY: Field is accessed mutably through a mutable reference.
		unsafe { ptr::addr_of_mut!((*self.inner.get()).next).write(value) }
	}
}

impl<T> Default for Pointer<T> {
	fn default() -> Self { Self::new() }
}

impl<T> fmt::Debug for Pointer<T> {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let next = self.next();
		f.debug_struct("Pointer").field("next", &next).finish()
	}
}

impl<T: PartialEq> PartialEq for Pointer<T> {
	fn eq(&self, other: &Self) -> bool { self.next() == other.next() }
}

impl<T: Eq> Eq for Pointer<T> {}

impl<T: PartialOrd> PartialOrd for Pointer<T> {
	fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> { self.next().partial_cmp(&other.next()) }
}

impl<T: Ord> Ord for Pointer<T> {
	fn cmp(&self, other: &Self) -> core::cmp::Ordering { self.next().cmp(&other.next()) }
}

/// We do not want the compiler to put the `noalias` attribute on mutable
/// references to this type, so the type has been made `!Unpin` with a
/// `PhantomPinned` field.
///
/// Additionally, we never access the `next` field directly, as any
/// such access would implicitly involve the creation of a reference to the
/// field, which we want to avoid since the fields are not `!Unpin`, and would
/// hence be given the `noalias` attribute if we were to do such an access. As
/// an alternative to accessing the fields directly, the `Pointer` type
/// provides getters and setters for the two fields, and those are implemented
/// using `ptr`-specific methods which avoids the creation of intermediate
/// references.
///
/// See this link for more information:
/// <https://github.com/rust-lang/rust/pull/82834>
struct PointerInner<T> {
	/// The next node in the list. null if there is no previous node.
	next: Option<NonNull<T>>,

	/// This type is !Unpin due to the heuristic from:
	/// <https://github.com/rust-lang/rust/pull/82834>
	_pin: PhantomPinned,
}

unsafe impl<T: Send> Send for Pointer<T> {}
unsafe impl<T: Sync> Sync for Pointer<T> {}

/// An iterator over the elements of a `LinkedList`.
///
/// This `struct` is created by [`LinkedList::iter()`]. See its
/// documentation for more.
#[must_use = "iterators are lazy and do nothing unless consumed"]
pub struct Iter<'a, L: 'a, T> {
	head: Option<NonNull<T>>,
	_marker: PhantomData<&'a L>,
}

impl<'a, L: Link> Iterator for Iter<'a, L, L::Target> {
	type Item = &'a L::Target;

	#[inline]
	fn next(&mut self) -> Option<Self::Item> {
		self.head.map(|node| unsafe {
			// let handle = ManuallyDrop::new(L::from_raw(node));
			// let raw = L::as_raw(&handle);
			self.head = L::pointer(node).as_ref().next();
			node.as_ref()
		})
	}
}

// impl<T: Link> IntrusiveSinglyLinkedList<T, T::Target> {
// 	pub fn for_each<F>(&mut self, mut f: F)
// 	where
// 		F: FnMut(&T::Handle),
// 	{
// 		let mut next = self.head;

// 		while let Some(curr) = next {
// 			unsafe {
// 				let handle = ManuallyDrop::new(T::from_raw(curr));
// 				f(&handle);
// 				next = T::pointer(curr).as_ref().next();
// 			}
// 		}
// 	}
// }

impl<L: Link> FusedIterator for Iter<'_, L, L::Target> {}

impl<L, T> Default for Iter<'_, L, T> {
	fn default() -> Self {
		Self {
			head: None,
			_marker: PhantomData,
		}
	}
}

#[cfg(test)]
mod tests {
	use alloc::boxed::Box;

	use super::*;

	#[test]
	fn test() {
		let mut list = SinglyLinkedList::<&Node<usize>, _>::new();
		let mut list2 = SinglyLinkedList::<&Node<usize>, _>::new();

		let node = Node::new(42);
		let node = unsafe { Pin::new_unchecked(&node) };
		let node_ref = node.as_ref();
		unsafe { list.push(node_ref) };

		assert!(!list.is_empty());
		assert!(list2.is_empty());

		let node2 = Box::pin(Node::new(43));
		let node2_ref = node2.as_ref();
		unsafe { list.push(node2_ref) };

		assert!(!node.pointer.has_next());
		assert!(node2.pointer.has_next());
		assert!(node2.pointer.next().map(|next| unsafe { <&Node<usize>>::from_raw(next) }) == Some(node));

		let node3 = Node::new(44);
		let node3 = unsafe { Pin::new_unchecked(&node3) };
		let node3_ref = node3.as_ref();
		unsafe { list2.push(node3_ref) };
		unsafe { list2.push(node2_ref) };

		assert!(!node.pointer.has_next());
		assert!(node2.pointer.has_next());
		assert!(node2.pointer.next().map(|next| unsafe { <&Node<usize>>::from_raw(next) }) == Some(node3));
	}
}
