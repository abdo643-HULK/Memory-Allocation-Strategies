use saga_core::{alloc::Layout, ptr::NonNull};

use saga_core::alloc::{AllocError, Allocator};

/// This allocator does not allocate any memory.
/// It is useful for testing purposes or when you want to disable memory allocation.
/// This allocator can be particularly useful when you want to compose data structures that are allocated tightly together and
/// thus the individual data structures do not need to allocate memory on their own.
///
/// - Example:
/// ```rust
/// use saga_alloc::{allocator::Empty, Allocator, collections::Vec};
///
/// struct MyCustomDataStructure<A: Allocator> {
/// 	data: Vec<u8, Empty>,
///		free_list: Vec<usize, Empty>,
/// 	allocator: A,
/// }
///
/// impl<A: Allocator> MyCustomDataStructure<A> {
/// 	fn new(allocator: A) -> Self {
///			let layout = Layout::array::<u8>(100);
///			let (layout, free_list_offset) = layout.extend(Layout::array::<usize>(10)).unwrap();
///
///			let ptr = allocator.allocate(layout).unwrap();
///
/// 		Self {
/// 			data: Vec::from_raw_parts_in(
/// 				ptr.cast::<u8>().add(data_offset),
/// 				0,
/// 				100
/// 				Empty,
/// 			),
/// 			free_list: Vec::from_raw_parts_in(
/// 				ptr.cast::<usize>().add(free_list_offset),
/// 				0,
/// 				10,
/// 				Empty,
/// 			),
/// 			allocator,
/// 		}
/// 	}
/// }
///
/// impl<A: Allocator> Drop for MyCustomDataStructure<A> {
/// 	fn drop(&mut self) {
/// 		// Deallocate the memory when the data structure is dropped
/// 		let layout = Layout::array::<u8>(100)
/// 			.extend(Layout::array::<usize>(10))
/// 			.unwrap();
///
///			// Safety: self.data has the pointer to start of the allocated memory
/// 		unsafe { self.allocator.deallocate(self.data.as_mut_ptr().cast(), layout).unwrap() };
/// 	}
/// }
///
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Empty;

unsafe impl Allocator for Empty {
	fn allocate(&self, _layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		Ok(NonNull::slice_from_raw_parts(NonNull::dangling(), 0))
	}

	unsafe fn deallocate(&self, _ptr: NonNull<u8>, _layout: Layout) {
		// No operation
	}
}
