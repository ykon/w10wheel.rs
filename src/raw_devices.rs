//! The mice of Raw Input: those connected, and what is told of each from the path of its interface
//! (as .NET, Host.fs)

use std::fs::OpenOptions;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::ptr::null_mut;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_Interface_PropertyW, CM_LOCATE_DEVNODE_NORMAL,
    CM_Locate_DevNodeW, CR_SUCCESS,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::HidD_GetProductString;
use windows_sys::Win32::Devices::Properties::{DEVPKEY_Device_HardwareIds, DEVPKEY_Device_InstanceId};
use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_READ, FILE_SHARE_WRITE};
use windows_sys::Win32::UI::Input::{
    GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RIDI_DEVICENAME, RIM_TYPEMOUSE,
};

use crate::win32::{Handle, to_wide_null};

/// Those connected (their hDevice): None if the list cannot be read
pub(crate) fn raw_mice() -> Option<Vec<usize>> {
    let item_size = size_of::<RAWINPUTDEVICELIST>() as u32;
    // Again if one has been connected between the two calls
    for _ in 0..3 {
        let mut count = 0;
        if unsafe { GetRawInputDeviceList(null_mut(), &mut count, item_size) } == u32::MAX {
            return None;
        }
        if count == 0 {
            return Some(Vec::new());
        }
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let read = unsafe { GetRawInputDeviceList(list.as_mut_ptr(), &mut count, item_size) };
        if read != u32::MAX {
            let mice = list.iter().take(read as usize).filter(|device| device.dwType == RIM_TYPEMOUSE);
            return Some(mice.map(|device| device.hDevice as usize).collect());
        }
    }
    None
}

/// The path of a device (of its interface), None if it cannot be read (e.g. removed)
pub(crate) fn device_path(device: usize) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut size = buffer.len() as u32;
    let read = unsafe {
        GetRawInputDeviceInfoW(device as Handle, RIDI_DEVICENAME, buffer.as_mut_ptr().cast(), &mut size)
    };
    if read == u32::MAX { None } else { first_text(&buffer) }
}

/// The first hardware ID of a device, from its path. About 1 ms, more for some: not on the hook
/// thread.
pub(crate) fn hardware_id(path: &str) -> Option<String> {
    let path = wide(path);
    let mut kind = 0;
    let mut buffer = [0u16; 2048];
    let mut size = size_of_val(&buffer) as u32;
    let result = unsafe {
        CM_Get_Device_Interface_PropertyW(
            path.as_ptr(),
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut size,
            0,
        )
    };
    if result != CR_SUCCESS {
        return None;
    }
    // An empty ID would be that of the root of all the devices
    let instance_id = wide(&first_text(&buffer)?);
    let mut node = 0;
    if unsafe { CM_Locate_DevNodeW(&mut node, instance_id.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) } != CR_SUCCESS {
        return None;
    }
    buffer.fill(0);
    size = size_of_val(&buffer) as u32;
    let result = unsafe {
        CM_Get_DevNode_PropertyW(
            node,
            &DEVPKEY_Device_HardwareIds,
            &mut kind,
            buffer.as_mut_ptr().cast(),
            &mut size,
            0,
        )
    };
    // A list of them
    if result == CR_SUCCESS { first_text(&buffer) } else { None }
}

/// The name of the product of a device, as the device tells it (often that of its receiver), from
/// its path. None if it has none (e.g. PS/2). It can be slow: not on the GUI thread.
pub fn product_name(path: &str) -> Option<String> {
    // Opened with no access: a mouse cannot be opened for reading
    let device =
        OpenOptions::new().access_mode(0).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(path).ok()?;
    let mut buffer = [0u16; 128];
    // In bytes, with no more than 126 characters and the null: the most a USB device tells
    let read = unsafe { HidD_GetProductString(device.as_raw_handle(), buffer.as_mut_ptr().cast(), 254) } != 0;
    let name = first_text(&buffer).filter(|_| read)?;
    Some(name.trim().to_owned()).filter(|name| !name.is_empty())
}

fn wide(text: &str) -> Vec<u16> {
    to_wide_null(std::ffi::OsStr::new(text))
}

/// The text up to the first null (or the end), None if it is empty
fn first_text(buffer: &[u16]) -> Option<String> {
    let text = buffer.split(|&unit| unit == 0).next()?;
    (!text.is_empty()).then(|| String::from_utf16_lossy(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_text_of_a_list_is_read() {
        let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        assert_eq!(first_text(&units("HID\\A\0HID\\B\0\0")).as_deref(), Some("HID\\A"));
        assert_eq!(first_text(&units("HID\\A")).as_deref(), Some("HID\\A"));
        assert_eq!(first_text(&units("\0")), None);
        assert_eq!(first_text(&[]), None);
    }

    /// The mice of this computer, if there are any: each is read, or not, with no failure
    #[test]
    fn the_mice_connected_are_read() {
        for device in raw_mice().expect("the list of the devices") {
            if let Some(path) = device_path(device) {
                let id = hardware_id(&path);
                assert!(id.is_none_or(|id| !id.is_empty()));
                assert!(product_name(&path).is_none_or(|name| name == name.trim() && !name.is_empty()));
            }
        }
        assert_eq!(device_path(usize::MAX), None);
        assert_eq!(hardware_id("none"), None);
        assert_eq!(product_name(r"\\?\none"), None);
    }
}
