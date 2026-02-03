use saga_core::{
	alloc::Layout,
	mem::{ManuallyDrop, MaybeUninit},
	ptr::NonNull,
};

use saga_core::{alloc::AllocError, cmp::usize};

use crate::{Allocator, Global, Vec};

pub use heapless::Vec as FixedVec;

pub struct EmptyAllocator;

unsafe impl Allocator for EmptyAllocator {
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> {
		debug_assert!(layout.size() == 0, "EmptyAllocator can only allocate ZSTs");
		Err(AllocError)
	}

	unsafe fn deallocate(&self, _ptr: NonNull<u8>, _layout: Layout) {}
}

#[derive(Debug)]
struct HeapData<T> {
	ptr: NonNull<T>,
	capacity: usize,
}

impl<T> Copy for HeapData<T> {}
impl<T> Clone for HeapData<T> {
	fn clone(&self) -> Self { *self }
}
impl<T> PartialEq for HeapData<T> {
	fn eq(&self, other: &Self) -> bool { self.ptr == other.ptr && self.capacity == other.capacity }
}
impl<T> Eq for HeapData<T> {}
impl<T> PartialOrd for HeapData<T> {
	fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> { Some(self.cmp(other)) }
}
impl<T> Ord for HeapData<T> {
	fn cmp(&self, other: &Self) -> core::cmp::Ordering {
		self.ptr.cmp(&other.ptr).then(self.capacity.cmp(&other.capacity))
	}
}

union Data<T, const N: usize> {
	inline: ManuallyDrop<[MaybeUninit<T>; N]>,
	heap: HeapData<T>,
}

impl<T, const N: usize> Data<T, N> {
	#[inline]
	const unsafe fn inline(&self) -> NonNull<T> { NonNull::from_ref(&self.inline).cast() }

	#[inline]
	unsafe fn inline_mut(&mut self) -> NonNull<T> { NonNull::from_mut(&mut self.inline).cast() }

	#[inline]
	const fn from_inline(inline: [MaybeUninit<T>; N]) -> Self {
		Self {
			inline: ManuallyDrop::new(inline),
		}
	}

	#[inline]
	const unsafe fn into_inline(self) -> [MaybeUninit<T>; N] { ManuallyDrop::into_inner(self.inline) }

	#[inline]
	const unsafe fn heap(&self) -> &HeapData<T> { &self.heap }

	#[inline]
	unsafe fn heap_mut(&mut self) -> &mut HeapData<T> { &mut self.heap }

	#[inline]
	unsafe fn vec<A: Allocator>(&self, len: usize, alloc: A) -> ManuallyDrop<Vec<T, A>> {
		let HeapData { ptr, capacity } = self.heap;
		// Safety: We rely on ManuallyDrop having the same layout as its inner type
		ManuallyDrop::new(Vec::from_raw_parts_in(ptr.as_ptr(), len, capacity, alloc))
	}

	#[inline]
	const fn from_heap(ptr: NonNull<T>, capacity: usize) -> Self {
		Self {
			heap: HeapData { ptr, capacity },
		}
	}
}

unsafe impl<T: Send, const N: usize> Send for Data<T, N> {}
unsafe impl<T: Sync, const N: usize> Sync for Data<T, N> {}

// https://github.com/facebook/folly/blob/main/folly/container/small_vector.h
pub struct SmallVec<T, const N: usize, A: Allocator = Global> {
	data: Data<T, N>,
	len: usize,
	alloc: A,
}

impl<T, const N: usize> SmallVec<T, N> {
	/*
	 * Figure out the max number of elements we should inline.  (If
	 * the user asks for less inlined elements than we can fit unioned
	 * into our value_type*, we will inline more than they asked.)
	 */
	const MAX_INLINE: usize = match N == 0 {
		true => 0,
		false => usize::max(size_of::<*const T>() / size_of::<T>(), N),
	};

	pub const fn new() -> Self { Self::new_in(Global) }
}

impl<T, const N: usize, A: Allocator> SmallVec<T, N, A> {
	pub const fn new_in(alloc: A) -> Self {
		Self {
			data: Data::from_inline(unsafe { MaybeUninit::uninit().assume_init() }),
			len: 0,
			alloc,
		}
	}

	pub fn capacity(&self) -> usize {
		match self.len <= N {
			true => N,
			false => unsafe { self.data.heap.capacity },
		}
	}

	/// Sets the length of a vector.
	///
	/// This will explicitly set the size of the vector, without actually
	/// modifying its buffers, so it is up to the caller to ensure that the
	/// vector is actually the specified size.
	pub unsafe fn set_len(&mut self, new_len: usize) {
		debug_assert!(new_len <= self.capacity());
		self.len = new_len;
	}

	/// Returns a tuple with (data ptr, len ptr, capacity)
	#[inline]
	fn triple_mut(&mut self) -> (NonNull<T>, &mut usize, usize) {
		unsafe {
			match self.spilled() {
				true => (self.data.heap().ptr, &mut self.len, self.data.heap().capacity),
				false => (self.data.inline_mut(), &mut self.len, N),
			}
		}
	}

	/// Returns `true` if the data has spilled into a separate heap-allocated buffer.
	#[inline]
	pub fn spilled(&self) -> bool { self.len > N }
}

impl<T, const N: usize, A: Allocator + Default> Default for SmallVec<T, N, A> {
	fn default() -> Self { Self::new_in(A::default()) }
}

// pub struct FixedVec<T, const N: usize> {
// 	base: Vec<T, EmptyAllocator>,
// 	data: [MaybeUninit<T>; N],
// }

// template <typename T, size_t nodeCount, bool bEnableOverflow = true, typename OverflowAllocator = typename eastl::conditional<bEnableOverflow, EASTLAllocatorType, EASTLDummyAllocatorType>::type>
// class fixed_vector : public vector<T, fixed_vector_allocator<sizeof(T), nodeCount, EASTL_ALIGN_OF(T), 0, bEnableOverflow, OverflowAllocator> > {}

// template <typename T, size_t nodeCount, bool bEnableOverflow, typename OverflowAllocator>
// inline fixed_vector<T, nodeCount, bEnableOverflow, OverflowAllocator>::fixed_vector()
//     : base_type(fixed_allocator_type(mBuffer.buffer))
// {
//     #if EASTL_NAME_ENABLED
//         get_allocator().set_name(EASTL_FIXED_VECTOR_DEFAULT_NAME);
//     #endif

//     mpBegin = mpEnd = (value_type*)&mBuffer.buffer[0];
//     internalCapacityPtr() = mpBegin + nodeCount;
// }
