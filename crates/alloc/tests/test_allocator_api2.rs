#![cfg(feature = "allocator_api")]

use std::{ops::Deref, println};

use allocator_api2::{
	alloc::{AllocError, Allocator},
	vec,
};
use saga_alloc::InlineAllocator;

#[repr(C, align(16))]
#[derive(Debug, Clone, PartialEq)]
struct Vec3([f32; 3]);

impl Vec3 {
	pub fn new(value: impl Into<[f32; 3]>) -> Self { Self(value.into()) }
}

impl Deref for Vec3 {
	type Target = [f32; 3];

	fn deref(&self) -> &Self::Target { &self.0 }
}

#[test]
fn test_inline_allocator() {
	use allocator_api2::vec::Vec;

	const CAPACITY: usize = 10;
	let positions_alloc = InlineAllocator::<Vec3, CAPACITY>::new();
	// let positions_alloc = unsafe { core::pin::Pin::new_unchecked(&positions_alloc) };
	let positions_alloc = core::pin::pin!(positions_alloc);
	let mut positions = Vec::<Vec3, _>::new_in(positions_alloc.as_ref());

	// let mut positions = Vec::<Vec3, _>::new_in(&positions_alloc);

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
	assert_eq!(positions.as_ptr(), positions_alloc.as_ptr().cast());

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
fn std_vec() {
	let a = 0;
	let (mut vec, b) = (Vec::new(), 4);
	vec.push(&a);
	vec.push(&2);
	vec.push(&3);
	vec.push(&b); // This only works because of #[may_dangle] and can't be immitated on stable

	assert_eq!(vec.len(), 4);
	assert_eq!(*vec[0], 1);
	assert_eq!(*vec[1], 2);
	assert_eq!(*vec[2], 3);
	assert_eq!(*vec[3], 4);
}
