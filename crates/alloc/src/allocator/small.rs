use saga_core::{
	alloc::Layout,
	cell::{Cell, UnsafeCell},
	mem::MaybeUninit,
	ptr::NonNull,
};

use crate::{
	AllocError,
	Capacity,
	allocator::{FixedAllocator, Global, combinator::Fallback},
};

pub type SmallAllocatorCombinator<T, const INLINE_ELEMENTS: usize, SecondaryAllocator = Global> =
	Fallback<FixedAllocator<T, INLINE_ELEMENTS>, SecondaryAllocator>;

pub struct SmallAllocator<
	T,
	const INLINE_ELEMENTS: usize,
	Cap: Capacity = usize,
	SecondaryAllocator: super::Allocator = Global,
> {
	inline_storage: UnsafeCell<[MaybeUninit<T>; INLINE_ELEMENTS]>,
	secondary_alloc: SecondaryAllocator,
	len: Cell<Cap>,
}

impl<T, Cap: Capacity, const INLINE_ELEMENTS: usize> SmallAllocator<T, INLINE_ELEMENTS, Cap> {
	pub const fn new() -> Self {
		Self {
			inline_storage: UnsafeCell::new(unsafe { MaybeUninit::uninit().assume_init() }),
			secondary_alloc: Global,
			len: Cell::new(Cap::DEFAULT),
		}
	}
}

impl<T, Cap: Capacity, SecondaryAllocator: super::Allocator, const INLINE_ELEMENTS: usize>
	SmallAllocator<T, INLINE_ELEMENTS, Cap, SecondaryAllocator>
{
	const ELEMENT_LAYOUT: Layout = Layout::new::<T>();
	const ELEMENT_SIZE: usize = Self::ELEMENT_LAYOUT.size();

	pub const fn new_in(alloc: SecondaryAllocator) -> Self {
		Self {
			inline_storage: UnsafeCell::new(unsafe { MaybeUninit::uninit().assume_init() }),
			secondary_alloc: alloc,
			len: Cell::new(Cap::DEFAULT),
		}
	}

	pub fn len(&self) -> usize { self.len.get().as_usize() }
}

impl<T, Cap: Capacity, SecondaryAllocator: super::Allocator, const INLINE_ELEMENTS: usize>
	SmallAllocator<T, INLINE_ELEMENTS, Cap, SecondaryAllocator>
{
	pub fn alloc_impl(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		let alloc_len = layout.size() / Self::ELEMENT_SIZE;

		if layout != Layout::array::<T>(alloc_len).or(Err(AllocError))? {
			return Err(AllocError);
		}

		if self.len() < INLINE_ELEMENTS {
			let old_len = self.len();
			let new_len = old_len + alloc_len;

			self.len.set(Cap::from_usize(new_len));

			if zeroed {
				unsafe { self.inline_storage.get().add(old_len).write_bytes(0, alloc_len) };
			}

			return Ok(NonNull::slice_from_raw_parts(
				unsafe { NonNull::new_unchecked(self.inline_storage.get().add(old_len).cast()) },
				layout.size(),
			));
		} else {
			let _ = match zeroed {
				true => self.secondary_alloc.allocate_zeroed(layout),
				false => self.secondary_alloc.allocate(layout),
			};
		}

		todo!()
	}
}

unsafe impl<T, Cap: Capacity, SecondaryAllocator: super::Allocator, const INLINE_ELEMENTS: usize> super::Allocator
	for SmallAllocator<T, INLINE_ELEMENTS, Cap, SecondaryAllocator>
{
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.alloc_impl(layout, false) }

	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.alloc_impl(layout, true) }

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let _ptr = ptr;
		let _layout = layout;

		todo!()
	}

	unsafe fn grow(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		todo!()
	}

	unsafe fn grow_zeroed(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		todo!()
	}

	unsafe fn shrink(
		&self,
		ptr: NonNull<u8>,
		old_layout: Layout,
		new_layout: Layout,
	) -> Result<NonNull<[u8]>, AllocError> {
		todo!()
	}
}

#[cfg(test)]
mod tests {
	use saga_core::alloc::Allocator;

	use super::*;
	use crate::allocator::combinator::mutex::MutexAllocator;

	#[test]
	fn test_small_allocator() {
		let alloc = SmallAllocator::<u8, 4>::new();
		let layout = Layout::array::<u8>(4).unwrap();
		let ptr = alloc.allocate(layout).unwrap();

		assert_eq!(ptr.as_ptr().cast::<u8>() as usize % 4, 0);
	}

	#[test]
	fn test_static() {
		#[allow(unused)]
		static SMALL_ALLOCATOR: MutexAllocator<SmallAllocator<u8, 16>> = MutexAllocator::new(SmallAllocator::new());
	}
}
