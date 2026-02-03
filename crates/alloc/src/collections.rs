pub(crate) mod raw_vec;

pub mod binary_heap;
pub mod bit_vec;
pub mod command_queue;
pub mod deque;
pub mod fixed_vec;
pub mod linear_set;
pub mod lru_cache;
pub mod ring_buffer;
pub mod singly_linked_list;
pub mod vec;
pub mod vec_deque;

use saga_core::{
	alloc::{Layout, LayoutError},
	fmt::Display,
};

pub use fixed_vec::FixedVec;

pub use command_queue::{Command, CommandBucket, CommandBuffer};
pub use heapless::Deque as FixedDeque;
pub use ring_buffer::{
	CircularBuffer,
	DoubleEndedCircularBuffer,
	DoubleEndedRingBuffer,
	Entry as RingBufferEntry,
	RingBuffer,
};
pub use singly_linked_list::{Node as SinglyLinkedListNode, SinglyLinkedList};
pub use vec::Vec;
pub use vec_deque::VecDeque;

/// The error type for `try_reserve` methods.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct TryReserveError {
	kind: TryReserveErrorKind,
}

impl TryReserveError {
	/// Details about the allocation that caused the error
	#[inline]
	#[must_use]
	pub fn kind(&self) -> TryReserveErrorKind { self.kind.clone() }
}

/// Details of the allocation that caused a `TryReserveError`
#[derive(Clone, PartialEq, Eq, Debug)]

pub enum TryReserveErrorKind {
	/// Error due to the computed capacity exceeding the collection's maximum
	/// (usually `isize::MAX` bytes).
	CapacityOverflow,

	/// The memory allocator returned an error
	AllocError {
		/// The layout of allocation request that failed
		layout: Layout,

		#[doc(hidden)]
		non_exhaustive: (),
	},
}

impl From<TryReserveErrorKind> for TryReserveError {
	#[inline]
	fn from(kind: TryReserveErrorKind) -> Self { Self { kind } }
}

impl From<LayoutError> for TryReserveErrorKind {
	/// Always evaluates to [`TryReserveErrorKind::CapacityOverflow`].
	#[inline]
	fn from(_: LayoutError) -> Self { TryReserveErrorKind::CapacityOverflow }
}

impl Display for TryReserveError {
	fn fmt(&self, fmt: &mut core::fmt::Formatter<'_>) -> core::result::Result<(), core::fmt::Error> {
		fmt.write_str("memory allocation failed")?;
		let reason = match self.kind {
			TryReserveErrorKind::CapacityOverflow => " because the computed capacity exceeded the collection's maximum",
			TryReserveErrorKind::AllocError { .. } => " because the memory allocator returned an error",
		};
		fmt.write_str(reason)
	}
}

#[cfg(feature = "std")]
impl std::error::Error for TryReserveError {}
