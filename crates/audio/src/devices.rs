use cpal::traits::{DeviceTrait, HostTrait};
use tgd_shared::{AudioDevice, AudioDevices};

/// Лучший доступный звуковой сервер: на Linux — PulseAudio/PipeWire (понятные имена
/// устройств и мониторы), иначе то, что cpal считает системным.
pub(crate) fn host() -> cpal::Host {
    #[cfg(target_os = "linux")]
    if let Ok(host) = cpal::host_from_id(cpal::HostId::PulseAudio) {
        return host;
    }
    cpal::default_host()
}

/// Id псевдоустройства «весь звук компьютера, кроме самого TgDisco» (только Windows).
#[cfg(windows)]
pub(crate) const SYSTEM_EXCEPT_SELF: &str = "system-except-self";

pub fn list_devices() -> AudioDevices {
    let host = host();
    let default_input = host.default_input_device().and_then(|d| id_of(&d));
    let default_output = host.default_output_device().and_then(|d| id_of(&d));

    let mut result = AudioDevices::default();
    if let Ok(devices) = host.input_devices() {
        for device in devices {
            if let Some(entry) = describe(&device, default_input.as_deref()) {
                if is_monitor(&entry.id) {
                    result.loopbacks.push(entry);
                } else {
                    result.inputs.push(entry);
                }
            }
        }
    }
    if let Ok(devices) = host.output_devices() {
        result.outputs = devices.filter_map(|d| describe(&d, default_output.as_deref())).collect();
    }

    // Монитор текущего выхода — самый вероятный выбор для стрима.
    if let Some(output) = &default_output {
        for monitor in &mut result.loopbacks {
            monitor.is_default = monitor.id == format!("{output}.monitor");
        }
        result.loopbacks.sort_by_key(|m| !m.is_default);
    }
    #[cfg(windows)]
    result.loopbacks.push(AudioDevice {
        id: SYSTEM_EXCEPT_SELF.into(),
        name: "Звук компьютера".into(),
        is_default: true,
    });
    result
}

fn is_monitor(id: &str) -> bool {
    cfg!(target_os = "linux") && id.ends_with(".monitor")
}

pub(crate) fn id_of(device: &cpal::Device) -> Option<String> {
    device.id().ok().map(|id| id.to_string())
}

fn describe(device: &cpal::Device, default: Option<&str>) -> Option<AudioDevice> {
    let id = id_of(device)?;
    let name = device.description().map(|d| d.name().to_owned()).unwrap_or_else(|_| id.clone());
    Some(AudioDevice { is_default: default == Some(id.as_str()), id, name })
}

/// Ищет устройство; пропавшее подменяется устройством по умолчанию.
pub(crate) fn find(id: Option<&str>, input: bool) -> Option<cpal::Device> {
    let host = host();
    let chosen = id.and_then(|id| id.parse().ok()).and_then(|id| host.device_by_id(&id));
    chosen.or_else(
        || {
            if input { host.default_input_device() } else { host.default_output_device() }
        },
    )
}
