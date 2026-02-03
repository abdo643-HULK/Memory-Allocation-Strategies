use saga_core::target;

use std::{fs, path::PathBuf};

fn main() {
	let target = target::from_env();
	match target.os.family {
		target::OsFamily::Windows => windows(target.cpu),
		target::OsFamily::Unix | target::OsFamily::Wasm => todo!(),
	}
}

pub fn windows(cpu: target::Cpu) {
	// 1. Determine the architecture (x64, x86, or arm64)
	let sdk_arch = match cpu.arch {
		target::CpuArch::x86_64 => "x64",
		target::CpuArch::x86 => "x86",
		target::CpuArch::aarch64 => "arm64",
		_ => cpu.arch.generic_name(),
	};

	// 2. Look for the Windows SDK directory
	// We check the default path, which is standard for VS/Build Tools installations
	let sdk_root = PathBuf::from(r"C:\Program Files (x86)\Windows Kits\10\Lib");

	// 3. Find the latest version folder (e.g., "10.0.22621.0")
	if sdk_root.exists()
		&& let Ok(entries) = fs::read_dir(&sdk_root)
	{
		let mut versions: Vec<_> = entries.filter_map(|e| e.ok()).map(|e| e.file_name()).collect();

		// Sort to get the highest version number
		versions.sort();

		if let Some(latest_version) = versions.last() {
			let lib_path = sdk_root.join(latest_version).join("um").join(sdk_arch);

			if lib_path.exists() {
				// 4. Tell Cargo to search this directory for libraries
				println!("cargo:rustc-link-search=native={}", lib_path.display());
				// 5. Explicitly link OneCore
				println!("cargo:rustc-link-lib=OneCore");
			}
		}
	}
}
