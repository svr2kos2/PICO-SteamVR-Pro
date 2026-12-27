//! MMDevice inventory and audio devices. Enumeration never opens a stream.
//! The audio thread calls open/read/write and owns all its COM interfaces.
mod pico;
mod wasapi;
use crate::audio::{Device, Endpoint, choices};
use std::{io, marker::PhantomData, rc::Rc};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::{
            PKEY_Device_ContainerId, PKEY_Device_FriendlyName, PKEY_DeviceInterface_FriendlyName,
        },
        Foundation::PROPERTYKEY,
        Media::Audio::{
            DEVICE_STATE_ACTIVE, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eCapture,
            eMultimedia, eRender,
        },
        System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize, STGM_READ, StructuredStorage::PropVariantToStringAlloc,
        },
    },
    core::{PWSTR, Result},
};

struct Apartment(PhantomData<Rc<()>>);
impl Apartment {
    fn enter() -> Result<Self> {
        // SAFETY: balanced on this same thread, also for S_FALSE.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        Ok(Self(PhantomData))
    }
    fn devices(&self) -> Result<IMMDeviceEnumerator> {
        // SAFETY: caller holds the apartment until all interfaces have dropped.
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER) }
    }
}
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

fn endpoint(device: &IMMDevice, capture: bool) -> Result<Endpoint> {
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

#[derive(Default)]
pub struct Inventory {
    pub devices: Vec<Device>,
    pub outputs: Vec<Device>,
}

fn active(devices: &IMMDeviceEnumerator) -> Result<Vec<Endpoint>> {
    // SAFETY: MMDevice inventory runs in the caller's COM apartment.
    unsafe {
        let mut all = Vec::new();
        for (flow, capture) in [(eCapture, true), (eRender, false)] {
            let list = devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
            for i in 0..list.GetCount()? {
                if let Ok(entry) = list.Item(i).and_then(|d| endpoint(&d, capture)) {
                    all.push(entry);
                }
            }
        }
        Ok(all)
    }
}

fn inventory(all: &[Endpoint]) -> Inventory {
    let mut outputs: Vec<_> = all
        .iter()
        .filter(|e| !e.capture && !e.id.is_empty() && !e.name.trim().is_empty())
        .map(|e| Device {
            id: e.id.clone(),
            name: e.name.clone(),
        })
        .collect();
    outputs.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    // Two active displays may have identical friendly names. Distinguish
    // them in the selector without changing their persisted endpoint IDs.
    for group in outputs.chunk_by_mut(|a, b| a.name == b.name) {
        if group.len() > 1 {
            for (n, item) in group.iter_mut().enumerate() {
                item.name = format!("{} ({})", item.name, n + 1);
            }
        }
    }
    Inventory {
        devices: choices(all),
        outputs,
    }
}

pub fn scan() -> Result<Inventory> {
    let apartment = Apartment::enter()?;
    let devices = apartment.devices()?;
    Ok(inventory(&active(&devices)?))
}

fn missing() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        "audio endpoint missing or ambiguous",
    )
}

/// Resolve the ID against *render* endpoints, even for loopback capture.
fn render(devices: &IMMDeviceEnumerator, id: Option<&str>) -> io::Result<IMMDevice> {
    // SAFETY: all returned COM interfaces stay on the audio thread.
    unsafe {
        if let Some(id) = id {
            let list = devices.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for i in 0..list.GetCount()? {
                let device = list.Item(i)?;
                if take_string(device.GetId()?)? == id {
                    return Ok(device);
                }
            }
            Err(missing())
        } else {
            Ok(devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?)
        }
    }
}

const PICO: &str = "PicoStreamingMicrophone";

pub struct Desktop {
    source: Endpoint,
    stream: wasapi::Loopback,
    _apartment: Apartment,
}

impl Desktop {
    pub fn open(id: Option<&str>) -> io::Result<Self> {
        let apartment = Apartment::enter()?;
        let devices = apartment.devices()?;
        let device = render(&devices, id)?;
        let source = endpoint(&device, false)?;
        let stream = wasapi::Loopback::open(&device)?;
        Ok(Self {
            source,
            stream,
            _apartment: apartment,
        })
    }

    pub fn read(&mut self, pcm: &mut [u8; 1920]) -> io::Result<()> {
        self.stream.read(pcm)
    }

    pub fn conflicts(&self, microphone: &Microphone) -> bool {
        match &microphone.writer {
            Writer::Pico(_) => self.source.adapter == PICO,
            Writer::Cable(id, _) => *id == self.source.id,
        }
    }
}

enum Writer {
    Pico(pico::Pin),
    Cable(String, wasapi::Cable),
}

pub struct Microphone {
    writer: Writer,
    _apartment: Apartment,
}

// Repeat the same allowlist and uniqueness checks as the panel at open time.
// A PICO capture maps to its KS pin. Other approved cables map to the only
// render endpoint in the same adapter and container.
fn route<'a>(all: &'a [Endpoint], id: &str) -> io::Result<&'a Endpoint> {
    if !choices(all).iter().any(|d| d.id == id) {
        return Err(missing());
    }
    let mic = all
        .iter()
        .find(|e| e.capture && e.id == id)
        .ok_or_else(missing)?;
    if mic.adapter == PICO {
        return Ok(mic);
    }
    all.iter()
        .find(|e| {
            !e.capture
                && !e.id.is_empty()
                && e.adapter == mic.adapter
                && e.container == mic.container
        })
        .ok_or_else(missing)
}

impl Microphone {
    pub fn open(id: &str) -> io::Result<Self> {
        let apartment = Apartment::enter()?;
        let devices = apartment.devices()?;
        let all = active(&devices)?;
        let target = route(&all, id)?;
        let writer = if target.adapter == PICO {
            Writer::Pico(pico::Pin::open(id)?)
        } else {
            let device = render(&devices, Some(&target.id))?;
            let actual = endpoint(&device, false)?;
            if actual.adapter != target.adapter || actual.container != target.container {
                return Err(missing());
            }
            Writer::Cable(target.id.clone(), wasapi::Cable::open(&device)?)
        };
        Ok(Self {
            writer,
            _apartment: apartment,
        })
    }

    pub fn write(&mut self, pcm: &[u8]) -> io::Result<()> {
        let block: &[u8; 960] = pcm.try_into().map_err(|_| io::ErrorKind::InvalidInput)?;
        match &mut self.writer {
            Writer::Pico(pin) => pin.write(block),
            Writer::Cable(_, stream) => stream.write(block),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(id: &str, capture: bool, adapter: &str, container: &str) -> Endpoint {
        Endpoint {
            id: id.into(),
            capture,
            name: id.into(),
            adapter: adapter.into(),
            container: container.into(),
        }
    }

    #[test]
    fn only_render_devices_can_be_selected_for_desktop_audio() {
        let e = endpoint("speaker-a", false, "HD Audio", "a");
        let d = Endpoint {
            id: "speaker-b".into(),
            ..e.clone()
        };
        let physical = endpoint("array", true, "HD Audio", "a");
        let devices = inventory(&[d, e, physical]);
        assert_eq!(devices.outputs.len(), 2);
        assert_eq!(devices.outputs[0].id, "speaker-a");
        assert_ne!(devices.outputs[0].name, devices.outputs[1].name);
        assert!(devices.devices.is_empty());
    }

    #[test]
    fn routes_recheck_adapter_and_container() {
        let cable = "VB-Audio Virtual Cable";
        let mut all = vec![
            endpoint("physical", true, "HD Audio", "a"),
            endpoint("desktop", false, "HD Audio", "a"),
            endpoint("mic", true, cable, "a"),
            endpoint("wrong", false, cable, "b"),
            endpoint("pico", true, PICO, "c"),
        ];
        assert!(route(&all, "physical").is_err());
        assert!(route(&all, "desktop").is_err());
        assert!(route(&all, "missing").is_err());
        assert!(route(&all, "mic").is_err());
        assert_eq!(route(&all, "pico").unwrap().id, "pico");
        all.push(endpoint("writer", false, cable, "a"));
        assert_eq!(route(&all, "mic").unwrap().id, "writer");
        assert!(route(&all, "writer").is_err());
        all.push(endpoint("ambiguous", false, cable, "a"));
        all.push(endpoint("pico2", true, PICO, "d"));
        assert!(route(&all, "mic").is_err());
        assert!(route(&all, "pico").is_err());
    }
}
