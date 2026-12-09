# DXC, the compiler of the translated programs

## The Windows SDK installs DXC's compiler and validator DLLs under its root, by version

The SDK's root is the registry value `KitsRoot10` of
`HKEY_LOCAL_MACHINE\SOFTWARE\Microsoft\Windows Kits\Installed Roots`; under it,
`bin\10.0.26100.0\x64\` holds `dxcompiler.dll` (the compiler) and `dxil.dll` (the validator, which
also signs what it accepts). On this machine both are version 1.9.2602, the root
`C:\Program Files (x86)\Windows Kits\10\`.

`shader` loads both from there, `dxil.dll` first: the compiler loads the validator by its bare
name, and a module already loaded under that name is the one it gets. The SDK version is pinned
here so that every translation uses the same compiler.

Source: observed: the registry value and the files on this machine (file versions 1.9.2602.17,
read from their properties); public:
https://github.com/microsoft/DirectXShaderCompiler/blob/main/lib/DxcSupport/dxcapi.use.cpp
(`kDxilLib`, the validator's bare name), and
https://learn.microsoft.com/en-us/windows/win32/dlls/dynamic-link-library-search-order
("Loaded-module list. The system can check to see whether a DLL with the same module name is
already loaded into memory (no matter which folder it was loaded from)").
Used by: `tempo_shader::dxc::Dxc::load`.

## Each DLL exports `DxcCreateInstance`, which makes the compiler, the utilities and the validator by class

`DxcCreateInstance(rclsid, riid, ppv)` gives `IDxcCompiler3` for `CLSID_DxcCompiler` and
`IDxcUtils` for `CLSID_DxcUtils` (from `dxcompiler.dll`), and `IDxcValidator` for
`CLSID_DxcValidator` (from `dxil.dll`). `IDxcCompiler3::Compile` takes the source in a
`DxcBuffer` and the command line's arguments (`-E` entry, `-T` profile), and returns an
`IDxcResult` whose status is the compilation's, with the object (`DXC_OUT_OBJECT`) and the
messages (`DXC_OUT_ERRORS`). `IDxcValidator::Validate` returns an operation result whose status
says whether the program is valid, and whose error buffer says why not.

Source: public:
https://github.com/microsoft/DirectXShaderCompiler/blob/main/include/dxc/dxcapi.h
(`DxcCreateInstance`, "Use DxcCreateInstance with CLSID_DxcValidator to obtain an instance of
this"), https://github.com/microsoft/DirectXShaderCompiler/wiki/Using-dxc.exe-and-dxcompiler.dll.
Used by: `tempo_shader::dxc::{Dxc::compile, Dxc::validate}`.
