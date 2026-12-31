//! Cliente mínimo do driver PawnIO (https://pawnio.eu).
//!
//! O PawnIO só executa módulos assinados pelo autor. Usamos o AMDFamily17
//! e o IntelMSR, e daqui só chamamos as funções de leitura deles.

use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, GENERIC_READ,
    GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;

use crate::win::wide;

const DEVICE_TYPE: u32 = 41394 << 16;
const IOCTL_LOAD_BINARY: u32 = DEVICE_TYPE | (0x821 << 2);
const IOCTL_EXECUTE: u32 = DEVICE_TYPE | (0x841 << 2);
const FN_NAME_LEN: usize = 32;

#[derive(Debug, Clone, PartialEq)]
pub enum OpenError {
    NotInstalled,
    NeedsAdmin,
    Other(u32),
}

pub struct PawnIo(HANDLE);

impl PawnIo {
    pub fn open() -> Result<Self, OpenError> {
        let handle = unsafe {
            CreateFileW(
                wide(r"\\?\GLOBALROOT\Device\PawnIO").as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            )
        };
        if handle != INVALID_HANDLE_VALUE {
            return Ok(Self(handle));
        }
        Err(match unsafe { GetLastError() } {
            ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => OpenError::NotInstalled,
            ERROR_ACCESS_DENIED => OpenError::NeedsAdmin,
            code => OpenError::Other(code),
        })
    }

    pub fn load(&self, module: &[u8]) -> Result<(), u32> {
        let mut read = 0;
        let ok = unsafe {
            DeviceIoControl(
                self.0,
                IOCTL_LOAD_BINARY,
                module.as_ptr().cast(),
                module.len() as u32,
                null_mut(),
                0,
                &mut read,
                null_mut(),
            )
        };
        if ok != 0 { Ok(()) } else { Err(unsafe { GetLastError() }) }
    }

    /// Chama uma função do módulo que recebe um valor e devolve outro.
    pub fn call(&self, name: &str, arg: u64) -> Result<u64, u32> {
        let mut input = [0u8; FN_NAME_LEN + 8];
        assert!(name.len() < FN_NAME_LEN);
        input[..name.len()].copy_from_slice(name.as_bytes());
        input[FN_NAME_LEN..].copy_from_slice(&arg.to_le_bytes());

        let mut out = 0u64;
        let mut read = 0;
        let ok = unsafe {
            DeviceIoControl(
                self.0,
                IOCTL_EXECUTE,
                input.as_ptr().cast(),
                input.len() as u32,
                (&raw mut out).cast(),
                8,
                &mut read,
                null_mut(),
            )
        };
        if ok != 0 && read == 8 { Ok(out) } else { Err(unsafe { GetLastError() }) }
    }
}

impl Drop for PawnIo {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}
