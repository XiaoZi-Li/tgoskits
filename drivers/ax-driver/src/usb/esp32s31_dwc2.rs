//! ESP32-S31 USB 2.0 OTG high-speed host binding.

use alloc::format;

use crab_usb::{
    Dwc2FifoSizes, Dwc2HostParams, Dwc2NewParams, Dwc2Quirks, Dwc2UtmiWidth, USBHost, usb_if::Speed,
};
use log::info;
use rdrive::{
    probe::OnProbeError,
    register::{ProbeFdt, ProbeKind, ProbeLevel, ProbePriority},
};

use super::{ProbeFdtUsbHost, usb_device_dma, usb_runtime};
use crate::mmio::iomap;

const DRIVER_NAME: &str = "usb-esp32s31-otghs";
const USB_OTGHS_MMIO_SIZE: usize = 0x10000;

crate::model_register!(
    name: "ESP32-S31 USB OTG HS host",
    level: ProbeLevel::PostKernel,
    priority: ProbePriority::DEFAULT,
    probe_kinds: &[ProbeKind::Fdt {
        compatibles: &["espressif,esp32s31-usb-otghs", "espressif,esp32s31-usb-host"],
        on_probe: probe,
    }],
);

fn probe(probe: ProbeFdt<'_>) -> Result<(), OnProbeError> {
    let info = probe.info();
    if let Some(mode) = info
        .node
        .as_node()
        .get_property("dr_mode")
        .and_then(|p| p.as_str())
    {
        if mode != "host" && mode != "otg" {
            return Err(OnProbeError::NotMatch);
        }
    }
    let reg = info.node.regs().first().copied().ok_or_else(|| {
        OnProbeError::other(format!(
            "[{DRIVER_NAME}] missing USB OTG HS register window"
        ))
    })?;
    let address = usize::try_from(reg.address).map_err(|_| {
        OnProbeError::other(format!(
            "[{DRIVER_NAME}] USB register address does not fit usize"
        ))
    })?;
    let size = reg
        .size
        .map(usize::try_from)
        .transpose()
        .map_err(|_| {
            OnProbeError::other(format!(
                "[{DRIVER_NAME}] USB register size does not fit usize"
            ))
        })?
        .unwrap_or(USB_OTGHS_MMIO_SIZE);
    let mmio = iomap(address, size)?;
    let mut params = Dwc2HostParams::sg2002();
    params.fifo = Dwc2FifoSizes {
        rx_depth: 512,
        non_periodic_tx_depth: 256,
        periodic_tx_depth: 256,
    };
    params.utmi = Dwc2UtmiWidth::Sixteen;
    params.quirks = Dwc2Quirks {
        otg_host_session_override: true,
        clear_utmi_override: false,
    };
    let host = USBHost::new_dwc2(Dwc2NewParams {
        mmio,
        dma: usb_device_dma(crate::binding_resolver::dma_coherency_from_fdt(info)),
        kernel: usb_runtime(),
        params,
    })
    .map_err(|error| {
        OnProbeError::other(format!("[{DRIVER_NAME}] host creation failed: {error}"))
    })?;
    let irq = probe.register_usb_host_with_root_hub_speed(DRIVER_NAME, host, Speed::High)?;
    info!("[usb] ESP32-S31 OTG HS host registered irq={irq:?}");
    Ok(())
}
