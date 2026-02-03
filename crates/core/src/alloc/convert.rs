use core::convert::Infallible;

use super::Allocator;

pub trait FromIn<T> {
	type Alloc: Allocator;

	#[must_use]
	fn from_in(value: T, alloc: Self::Alloc) -> Self;
}

pub trait IntoIn<T> {
	type Alloc: Allocator;

	/// Converts this type into the (usually inferred) input type.
	#[must_use]
	fn into_in(self, alloc: Self::Alloc) -> T;
}

pub trait TryFromIn<T>: Sized {
	type Alloc: Allocator;

	/// The type returned in the event of a conversion error.
	type Error;

	/// Performs the conversion.
	fn try_from_in(value: T, alloc: Self::Alloc) -> Result<Self, Self::Error>;
}

pub trait TryIntoIn<T> {
	type Alloc: Allocator;

	/// The type returned in the event of a conversion error.
	type Error;

	/// Performs the conversion.
	fn try_into_in(self, alloc: Self::Alloc) -> Result<T, Self::Error>;
}

////////////////////////////////////////////////////////////////////////////////
// GENERIC IMPLS
////////////////////////////////////////////////////////////////////////////////

impl<T, U: FromIn<T>> IntoIn<U> for T {
	type Alloc = U::Alloc;

	#[inline]
	fn into_in(self, alloc: Self::Alloc) -> U { U::from_in(self, alloc) }
}

// impl<T: FromIn<Infallible, Alloc = A>, A: Allocator> From<Infallible> for T {
// 	fn from(t: Infallible) -> T { t }
// }

// TryFrom implies TryInto
impl<T, U> TryIntoIn<U> for T
where
	U: TryFromIn<T>,
{
	type Alloc = U::Alloc;
	type Error = U::Error;

	#[inline]
	fn try_into_in(self, alloc: Self::Alloc) -> Result<U, Self::Error> { U::try_from_in(self, alloc) }
}

// Infallible conversions are semantically equivalent to fallible conversions
// with an uninhabited error type.
impl<T, U> TryFromIn<U> for T
where
	U: IntoIn<T>,
{
	type Alloc = U::Alloc;
	type Error = Infallible;

	#[inline]
	fn try_from_in(value: U, alloc: Self::Alloc) -> Result<Self, Self::Error> { Ok(U::into_in(value, alloc)) }
}
