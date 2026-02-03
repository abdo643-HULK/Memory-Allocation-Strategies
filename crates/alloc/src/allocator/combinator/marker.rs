use saga_core::{alloc::Layout, cell::Cell, num::NonZero, ptr::NonNull};

use crate::{AllocError, Allocator, Global, Owning, Resettable, Usage, allocator::ResetHint};

/// A trait for allocators that support bulk allocations and a stack-like (or bump), resettable memory model.
///
/// This trait is the "Strategy" in a policy-based design.
/// It only defines *what* the allocator can do with its memory, not the *policy* for how
/// it's done safely.
/// It exposes the low-level, unsafe tools for state management. The `MarkerAllocator`
/// struct then uses these tools to provide a safe, high-level API.
pub trait Markable {
	/// A lightweight, copyable handle representing a specific point in the allocator's state.
	type Marker: Copy;

	/// Returns a marker representing the current state of the allocator.
	fn create_marker(&self) -> Self::Marker;

	/// Resets the allocator's state to a previous marker.
	///
	/// # Safety
	/// The caller must ensure that no pointers to memory allocated after this marker
	/// are still in use. This is typically managed by an RAII guard.
	unsafe fn reset_to_marker(&self, marker: Self::Marker);
}

const ROOT_MARKER_DEPTH: usize = 1;

/// The central safety manager for any `Markable` allocator.
///
/// This struct wraps a `Markable` allocator and provides the primary entry point (`marker()`)
/// to create a safe, RAII-based scope. It contains all the runtime logic to prevent
/// sibling scopes and misuse of parent scopes.
#[derive(Debug, PartialEq, Eq)]
pub struct MarkerAllocator<A> {
	parent: A,
	active_depth: Cell<usize>,
}

impl<A> MarkerAllocator<A> {
	#[inline]
	pub const fn new(parent: A) -> Self {
		Self {
			parent,
			active_depth: Cell::new(ROOT_MARKER_DEPTH),
		}
	}

	#[inline]
	pub const fn depth(&self) -> usize { self.active_depth.get() }

	#[inline]
	pub const fn parent(&self) -> &A { &self.parent }

	#[inline]
	pub const fn parent_mut(&mut self) -> &mut A { &mut self.parent }

	#[inline]
	pub fn into_parent(self) -> A { self.parent }
}

impl<A: Markable> MarkerAllocator<A> {
	pub fn marker<'a>(&'a mut self) -> Marker<'a, A> {
		Marker {
			allocator: self,
			raw: self.parent.create_marker(),
			depth: self.active_depth.get(),
		}
	}
}

impl<A: Resettable> Resettable for MarkerAllocator<A> {
	#[inline]
	fn reset(&mut self, mode: crate::allocator::ResetHint) -> Result<(), crate::allocator::Unsupported> {
		self.parent.reset(mode)
	}

	#[inline]
	unsafe fn reset_unchecked(&self, mode: crate::allocator::ResetHint) -> Result<(), crate::allocator::Unsupported> {
		//? Why don't we `debug_assert(self.active_depth.get() == INITIAL_MARKER_DEPTH)`?
		// Because the user might deliberately want to reset everything at once (whithout dropping markers)
		// and is aware of the implications. The safety contract is still upheld
		// as long as they ensure no pointers to memory allocated after the reset are used.
		unsafe { self.parent.reset_unchecked(mode) }
	}
}

impl<A: Owning> Owning for MarkerAllocator<A> {
	fn owns(&self, ptr: NonNull<u8>, layout: Layout) -> bool { self.parent.owns(ptr, layout) }
}

impl<A: Markable + Usage> Usage for MarkerAllocator<A> {
	#[inline]
	fn capacity(&self) -> usize { self.parent.capacity() }

	#[inline]
	fn used(&self) -> usize { self.parent.used() }

	#[inline]
	fn remaining(&self) -> usize { self.capacity() - self.used() }
}

impl<A: Markable> Markable for MarkerAllocator<A> {
	type Marker = A::Marker;

	fn create_marker(&self) -> Self::Marker { self.parent.create_marker() }

	unsafe fn reset_to_marker(&self, marker: Self::Marker) { unsafe { self.parent.reset_to_marker(marker) } }
}

const ERROR_MSG: &str = "Cannot perform memory operations while a nested marker is active.";

#[derive(Debug)]
pub struct Marker<'a, A: Markable> {
	pub allocator: &'a MarkerAllocator<A>,
	raw: A::Marker,
	depth: usize,
}

impl<'a, A: Markable> Marker<'a, A> {
	#[inline]
	pub const fn into_raw_parts(self) -> (A::Marker, usize, &'a MarkerAllocator<A>) {
		let (raw, depth, allocator) = (self.raw, self.depth, self.allocator);
		core::mem::forget(self);
		(raw, depth, allocator)
	}

	#[inline]
	pub const unsafe fn from_raw_parts(raw: A::Marker, depth: usize, allocator: &'a MarkerAllocator<A>) -> Self {
		Self { allocator, raw, depth }
	}
}

impl<A: Markable> Drop for Marker<'_, A> {
	#[inline]
	fn drop(&mut self) {
		// If we're panicking, we can't guarantee that the depth checks will hold,
		// because the user might have panicked while holding a nested marker.
		// In this case, we skip the depth check and let the memory leak.
		// This is a trade-off to avoid double panics and leaking memory is preferable to aborting the program.
		// Also usually the allocator will clean up on drop anyway.
		#[cfg(any(feature = "std", test))]
		if std::thread::panicking() {
			return;
		}

		assert!(
			self.depth == self.allocator.active_depth.get(),
			"Cannot end a marker while a nested marker is active."
		);

		// Safety: We have exclusive access to the allocator because we are the only active marker at this depth.
		unsafe { self.allocator.reset_to_marker(self.raw) };

		self.allocator.active_depth.set(self.depth - 1);
	}
}

impl<A: Markable> Marker<'_, A> {
	pub const fn depth(&self) -> usize { self.depth }

	#[inline]
	pub fn nest<'a>(&'a self) -> Marker<'a, A> {
		assert!(
			self.depth == self.allocator.active_depth.get(),
			"Cannot create a nested marker while another marker is active. Current depth: {}, active depth: {}",
			self.depth,
			self.allocator.active_depth.get()
		);

		self.allocator.active_depth.set(self.depth + 1);

		Marker {
			allocator: self.allocator,
			raw: self.allocator.parent.create_marker(),
			depth: self.allocator.active_depth.get(),
		}
	}

	pub fn end(self) {}
}

unsafe impl<'id, A: Markable + Allocator> Allocator for Marker<'id, A> {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		assert!(self.depth == self.allocator.active_depth.get(), "{ERROR_MSG}");
		self.allocator.parent.allocate(layout)
	}

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		assert!(self.depth == self.allocator.active_depth.get(), "{ERROR_MSG}");
		self.allocator.parent.allocate_zeroed(layout)
	}

	unsafe fn deallocate(&self, _ptr: NonNull<u8>, _layout: Layout) {
		// Marker doesn't deallocate memory until they are freed to a stack allocator
	}

	unsafe fn resize(&self, ptr: NonNull<u8>, layout: Layout, new_size: NonZero<usize>) -> Result<(), AllocError> {
		assert!(self.depth == self.allocator.active_depth.get(), "{ERROR_MSG}");
		unsafe { self.allocator.parent.resize(ptr, layout, new_size) }
	}

	unsafe fn resize_zeroed(
		&self,
		ptr: NonNull<u8>,
		layout: Layout,
		new_size: NonZero<usize>,
	) -> Result<(), AllocError> {
		assert!(self.depth == self.allocator.active_depth.get(), "{ERROR_MSG}");
		unsafe { self.allocator.parent.resize_zeroed(ptr, layout, new_size) }
	}

	unsafe fn reallocate(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		assert!(self.depth == self.allocator.active_depth.get(), "{ERROR_MSG}");
		unsafe { self.allocator.parent.reallocate(ptr, old_layout, new_layout) }
	}

	unsafe fn reallocate_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		assert!(self.depth == self.allocator.active_depth.get(), "{ERROR_MSG}");
		unsafe { self.allocator.parent.reallocate_zeroed(ptr, old_layout, new_layout) }
	}
}

impl<A: Markable> Resettable for Marker<'_, A> {
	/// Resets the allocator to the state captured by this marker.
	/// This means all allocations made after this marker was created are invalidated.
	/// The `mode` parameter is ignored because markers always reset to a specific point.
	///
	/// # Safety
	/// The caller must ensure that no pointers to memory allocated after this marker are still in use.
	#[inline]
	unsafe fn reset_unchecked(&self, hint: crate::allocator::ResetHint) -> Result<(), crate::allocator::Unsupported> {
		let ResetHint::Release = hint else { return Err(crate::allocator::Unsupported) };
		unsafe { self.allocator.reset_to_marker(self.raw) };
		self.allocator.active_depth.set(self.depth);
		Ok(())
	}
}

impl<A: Markable + Usage> Usage for Marker<'_, A> {
	#[inline]
	fn capacity(&self) -> usize { self.allocator.capacity() }

	#[inline]
	fn used(&self) -> usize { self.allocator.used() }

	#[inline]
	fn remaining(&self) -> usize { self.allocator.remaining() }
}

#[cfg(test)]
mod test {
	use crate::allocator::{ResetHint, StackAllocator, policies::GrowForward};

	use super::*;

	#[test]
	fn test_marker_allocator() {
		let mut marker_alloc = MarkerAllocator::new(StackAllocator::<Global, GrowForward>::new(1024).unwrap());
		assert_eq!(marker_alloc.active_depth.get(), ROOT_MARKER_DEPTH);

		let root = marker_alloc.marker();
		assert_eq!(root.allocator.depth(), ROOT_MARKER_DEPTH);

		let _alloc1 = root.allocate(Layout::from_size_align(16, 8).unwrap()).unwrap();

		{
			let marker2 = root.nest();
			assert_eq!(marker2.allocator.depth(), ROOT_MARKER_DEPTH + 1);

			let _alloc2 = marker2.allocate(Layout::from_size_align(32, 8).unwrap()).unwrap();

			{
				let marker3 = marker2.nest();
				assert_eq!(marker3.allocator.depth(), ROOT_MARKER_DEPTH + 2);

				let _alloc3 = marker3.allocate(Layout::from_size_align(64, 8).unwrap()).unwrap();
			}

			assert_eq!(marker2.allocator.depth(), ROOT_MARKER_DEPTH + 1);
		}

		assert_eq!(root.allocator.depth(), ROOT_MARKER_DEPTH);
	}

	#[test]
	#[should_panic]
	fn test_forget_nested_marker() {
		let mut marker_alloc = MarkerAllocator::new(StackAllocator::<Global, GrowForward>::new(1024).unwrap());
		assert_eq!(marker_alloc.depth(), ROOT_MARKER_DEPTH);

		let root = marker_alloc.marker();
		assert_eq!(root.allocator.depth(), ROOT_MARKER_DEPTH);

		{
			let marker2 = root.nest();
			assert_eq!(marker2.allocator.depth(), ROOT_MARKER_DEPTH + 1);
			core::mem::forget(marker2);

			// This will panic because `marker2` destructor was not called and the depth was not decremented.
			// Parents can't be used or dropped while a nested marker is active
			let _marker2_copy = root.nest();
		}
	}

	#[test]
	fn test_forget_nested_marker_reset_unchecked() {
		let mut marker_alloc = MarkerAllocator::new(StackAllocator::<Global, GrowForward>::new(1024).unwrap());
		assert_eq!(marker_alloc.depth(), ROOT_MARKER_DEPTH);

		let mut root = marker_alloc.marker();
		assert_eq!(root.allocator.depth(), ROOT_MARKER_DEPTH);

		{
			let marker2 = root.nest();

			assert_eq!(marker2.allocator.depth(), ROOT_MARKER_DEPTH + 1);

			// This will panic because `marker2` destructor was not called and the depth was not decremented.
			// Parents can't be used or dropped while a nested marker is active
			let marker3 = marker2.nest();

			core::mem::forget(marker3);
			core::mem::forget(marker2);
		}

		root.reset(ResetHint::Release);

		assert_eq!(root.allocator.depth(), ROOT_MARKER_DEPTH);
	}

	// #[test]
	// fn test_marker() {
	// 	test_log::env_logger::init();

	// 	let mut allocator = Stack::<Global, true>::new(Bytes::KiB(10).as_bytes()).unwrap();

	// 	// let val = allocator.alloc_box([1.0_f32, 2.0, 3.0, 4.0]).unwrap();

	// 	let mut val = Box::new_in([1.0_f32, 2.0, 3.0, 4.0], &allocator);

	// 	{
	// 		let mut marker = unsafe { Box::allocator(&mut val).marker() };

	// 		debug!("Marker created at offset: {}", marker.raw.offset);

	// 		// allocator.alloc_with([5.0_f32, 6.0, 7.0, 8.0]).unwrap(); // Uncommenting this line will cause a compiler error

	// 		marker.alloc_with([9.0_f32, 10.0, 11.0, 12.0]).unwrap();

	// 		let mut inner_marker = marker.marker();

	// 		let rotation = inner_marker.allocate(Layout::new::<[f32; 4]>()).unwrap();

	// 		{
	// 			let marker = inner_marker.marker();

	// 			marker.alloc_with([13.0_f32, 14.0, 15.0, 16.0]).unwrap();
	// 		}

	// 		// let inner_marker2 = marker.marker();

	// 		// let rot = inner_marker2.allocate(Layout::new::<[f32; 4]>()).unwrap();
	// 	}

	// 	debug!("Marker dropped, deallocating memory");
	// }
}
