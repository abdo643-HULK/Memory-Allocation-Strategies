use saga_core::{alloc::Layout, ptr::NonNull};

use saga_core::alloc::{AllocError, Allocator};

use crate::{
	Owning,
	Resettable,
	Usage,
	Vec,
	allocator::bitmapped_block::Const,
	delegate_owning,
	delegate_resettable,
	delegate_usage,
};

#[inline(always)]
pub const fn calculate_buckets(min: usize, max: usize, step: usize) -> usize { (max + 1 - min) / step }

pub trait Policy {
	type Buckets<A>;
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RuntimePolicy {
	pub min: usize,
	pub max: usize,
	pub step: usize,
}

impl Policy for RuntimePolicy {
	type Buckets<A> = Vec<A>;
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(transparent)]
pub struct ConstPolicy<const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize>;

impl<const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize> Policy
	for ConstPolicy<MIN, MAX, STEP, BUCKETS>
{
	type Buckets<A> = [A; BUCKETS];
}

#[macro_export]
macro_rules! bucket {
	(in $alloc:ty, $min:expr, $max:expr, $step:expr) => {
		$crate::allocator::combinator::Bucketizer::<
			$alloc,
			$min,
			$max,
			$step,
			{ $crate::allocator::combinator::calculate_buckets($min, $max, $step) },
		>
	};
	(in $alloc:ty, $min:expr, $max:expr) => {
		$crate::allocator::combinator::Bucketizer::<
			$alloc,
			$min,
			$max,
			1,
			{ $crate::allocator::combinator::calculate_buckets($min, $max, 1) },
		>
	};
	($min:expr, $max:expr, $step:expr) => {
		$crate::allocator::combinator::Bucketizer::<
			Global,
			$min,
			$max,
			$step,
			{ $crate::allocator::combinator::calculate_buckets($min, $max, $step) },
		>
	};
	($min:expr, $max:expr) => {
		$crate::allocator::combinator::Bucketizer::<
			Global,
			$min,
			$max,
			1,
			{ $crate::allocator::combinator::calculate_buckets($min, $max, 1) },
		>
	};
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Bucketizer<A, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize> {
	/// The array of allocators is publicly available for e.g. initialization and inspection.
	pub buckets: [A; BUCKETS],
}

impl<A, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize>
	Bucketizer<A, MIN, MAX, STEP, BUCKETS>
{
	#[inline(always)]
	pub const fn new(buckets: [A; BUCKETS]) -> Self { Self { buckets } }

	#[inline]
	pub fn from_allocator(allocator: A) -> Self
	where
		A: Clone,
	{
		Self {
			buckets: core::array::from_fn(|_| allocator.clone()),
		}
	}
}

impl<A, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize>
	Bucketizer<A, MIN, MAX, STEP, BUCKETS>
{
	pub const MIN: usize = MIN;
	pub const MAX: usize = MAX;
	pub const STEP: usize = STEP;
	pub const BUCKETS: usize = BUCKETS;

	#[doc(hidden)]
	const _ASSERT: () = {
		assert!(
			Self::MAX >= Self::MIN,
			"MAX must be greater than or equal to MIN when instantiating Bucketizer"
		);

		assert!(
			(Self::MAX - (Self::MIN - 1)) % Self::STEP == 0,
			"Invalid limits when instantiating Bucketizer"
		);

		assert!(
			Self::BUCKETS == calculate_buckets(Self::MIN, Self::MAX, Self::STEP),
			"BUCKETS constant does not match calculated number of buckets"
		);
	};

	#[inline(always)]
	pub const fn min(&self) -> usize { Self::MIN }

	#[inline(always)]
	pub const fn max(&self) -> usize { Self::MAX }

	#[inline(always)]
	pub const fn step(&self) -> usize { Self::STEP }

	#[inline(always)]
	pub const fn buckets(&self) -> usize { Self::BUCKETS }

	/// Rounds up to the maximum size of the bucket in which `bytes` falls.
	#[inline(always)]
	pub const fn good_alloc_size(&self, size: usize) -> usize {
		// round up bytes such that bytes - min + 1 is a multiple of step
		assert!(size >= MIN, "Requested size is below minimum bucket size");
		let min_1 = MIN - 1;
		min_1 + (size - min_1).next_multiple_of(self.step())
	}

	fn allocator_for(&self, layout: Layout) -> Option<&A> {
		let i = (layout.size() - MIN) / STEP;
		self.buckets.get(i)
	}

	// fn index_for(&self, layout: Layout) -> Option<usize> {
	// 	let i = (layout.size() - MIN) / STEP;
	// 	match i < BUCKETS {
	// 		true => Some(i),
	// 		false => None,
	// 	}
	// }
}

impl<A: Allocator, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize>
	Bucketizer<A, MIN, MAX, STEP, BUCKETS>
{
	fn allocate(&self, layout: Layout, zeroed: bool) -> Result<NonNull<[u8]>, AllocError> {
		let alloc = self.allocator_for(layout).ok_or(AllocError)?;
		let actual = self.good_alloc_size(layout.size());
		let ptr = alloc.allocate(unsafe { Layout::from_size_align_unchecked(actual, layout.align()) })?;
		Ok(NonNull::slice_from_raw_parts(ptr.cast::<u8>(), layout.size()))
	}

	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) {
		let Some(alloc) = self.allocator_for(layout) else { return };
		unsafe {
			alloc.deallocate(
				ptr,
				Layout::from_size_align_unchecked(self.good_alloc_size(layout.size()), layout.align()),
			)
		}
	}
}

impl<A: Default, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize> Default
	for Bucketizer<A, MIN, MAX, STEP, BUCKETS>
{
	#[inline(always)]
	fn default() -> Self { Self::new(core::array::from_fn(|_| A::default())) }
}

unsafe impl<A: Allocator, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize> Allocator
	for Bucketizer<A, MIN, MAX, STEP, BUCKETS>
{
	#[inline]
	fn allocate(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, false) }

	#[inline]
	fn allocate_zeroed(&self, layout: Layout) -> Result<NonNull<[u8]>, AllocError> { self.allocate(layout, true) }

	#[inline]
	unsafe fn deallocate(&self, ptr: NonNull<u8>, layout: Layout) { self.deallocate(ptr, layout) }
}

impl<A: Resettable, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize> Resettable
	for Bucketizer<A, MIN, MAX, STEP, BUCKETS>
{
	delegate_resettable!(iter buckets);
}

impl<A: Owning, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize> Owning
	for Bucketizer<A, MIN, MAX, STEP, BUCKETS>
{
	delegate_owning!(iter buckets);
}

impl<A: Usage, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize> Usage
	for Bucketizer<A, MIN, MAX, STEP, BUCKETS>
{
	delegate_usage!(iter buckets);
}

impl<A, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize> From<[A; BUCKETS]>
	for Bucketizer<A, MIN, MAX, STEP, BUCKETS>
{
	fn from(value: [A; BUCKETS]) -> Self { Self::new(value) }
}

impl<A, const MIN: usize, const MAX: usize, const STEP: usize, const BUCKETS: usize> From<A>
	for Bucketizer<A, MIN, MAX, STEP, BUCKETS>
where
	A: Clone,
{
	fn from(value: A) -> Self { Self::from_allocator(value) }
}
