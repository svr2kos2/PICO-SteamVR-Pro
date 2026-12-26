//! Read-only MMDevice inventory. No capture client, render client or volume
//! interface is opened. All COM pointers stay on the enumeration thread.
use crate::audio::{Device, Endpoint, choices};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::{
            PKEY_Device_ContainerId, PKEY_Device_FriendlyName, PKEY_DeviceInterface_FriendlyName,
        },
        Foundation::PROPERTYKEY,
        Media::Audio::{
            DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture,
            eRender,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, STGM_READ, StructuredStorage::PropVariantToStringAlloc,
        },
    },
    core::{PWSTR, Result},
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: constructed once per successful initialization on this thread.
        unsafe { CoUninitialize() };
    }
}

/// The argument must be a NUL-terminated string allocated by COM for the caller.
unsafe fn take_string(value: PWSTR) -> Result<String> {
    // SAFETY: ownership is transferred by GetId / PropVariantToStringAlloc.
    unsafe {
        let result = value.to_string();
        CoTaskMemFree(Some(value.as_ptr().cast()));
        Ok(result?)
    }
}

fn endpoint(device: IMMDevice, capture: bool) -> Result<Endpoint> {
    // SAFETY: a live COM apartment owns device and its read-only property store.
    // PROPVARIANT has a Drop implementation in windows-rs.
    unsafe {
        let props = device.OpenPropertyStore(STGM_READ)?;
        let text = |key: &PROPERTYKEY| -> Result<String> {
            let value = props.GetValue(key)?;
            take_string(PropVariantToStringAlloc(&value)?)
        };
        Ok(Endpoint {
            capture,
            id: take_string(device.GetId()?)?,
            name: text(&PKEY_Device_FriendlyName)?,
            adapter: text(&PKEY_DeviceInterface_FriendlyName).unwrap_or_default(),
            container: text(&PKEY_Device_ContainerId).unwrap_or_default(),
        })
    }
}

pub fn scan() -> Result<Vec<Device>> {
    // SAFETY: COM is initialized on this thread and guards are dropped in
    // reverse declaration order, after all enumerators and stores.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        let _apartment = Apartment;
        let devices: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
        let mut all = Vec::new();
        for (flow, capture) in [(eCapture, true), (eRender, false)] {
            let list = devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            for i in 0..list.GetCount()? {
                if let Ok(entry) = list.Item(i).and_then(|d| endpoint(d, capture)) {
                    all.push(entry);
                }
            }
        }
        Ok(choices(&all))
    }
}
