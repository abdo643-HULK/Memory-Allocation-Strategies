use saga_core::{ffi::c_int, ptr::NonNull};

use super::{Error, sys::unix::MAP_FAILED};

pub use super::sys::linux as sys;

pub unsafe fn mremap(ptr: NonNull<[u8]>, new_size: usize, flags: MemoryRemapFlags) -> Result<NonNull<[u8]>, Error> {
	let res = unsafe { sys::mremap(ptr.as_ptr().cast(), ptr.len(), new_size, flags.bits() as c_int) };
	match res == MAP_FAILED {
		true => Err(Error::last_os_error()),
		false => Ok(unsafe { NonNull::new_unchecked(core::slice::from_raw_parts_mut(res as *mut u8, new_size)) }),
	}
}

bitflags::bitflags! {
	pub struct MemoryRemapFlags: u32 {
		const MAYMOVE = sys::MREMAP_MAYMOVE as u32;
		const FIXED = sys::MREMAP_FIXED as u32;
		const DONTUNMAP = sys::MREMAP_DONTUNMAP as u32;
	}
}

pub mod auxv {
	use saga_core::{ffi::c_ulong, num::NonZero, ptr::NonNull};

	use super::{Error, sys};

	pub fn get<E: AuxEntry>() -> Result<E::Value, Error> {
		match NonZero::new(sys::auxv::getauxval(E::KEY)) {
			Some(val) => Ok(E::Value::from(val.get())),
			None => Err(Error::from_code(sys::error::ENOENT)),
		}
	}

	pub trait AuxEntry: Sized {
		const KEY: c_ulong;

		type Value: From<c_ulong>;

		fn get() -> Result<Self::Value, Error> { get::<Self>() }
	}

	pub struct PageSize;

	impl AuxEntry for PageSize {
		const KEY: c_ulong = sys::auxv::AT_PAGESZ;

		type Value = u32;
	}

	pub struct EffectiveGid;

	impl AuxEntry for EffectiveGid {
		const KEY: c_ulong = sys::auxv::AT_EGID;

		type Value = u32;
	}

	pub struct EffectiveUid;

	impl AuxEntry for EffectiveUid {
		const KEY: c_ulong = sys::auxv::AT_EUID;

		type Value = u32;
	}
}
