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

use super::{usb_device_dma, usb_runtime};
use crate::mmio::iomap;
use crate::BindingInfo;
use irq_framework::{HwIrq, IrqDomainId, IrqId};

const DRIVER_NAME: &str = "usb-esp32s31-otghs";
const USB_OTGHS_MMIO_SIZE: usize = 0x10000;

const CNNT_SYS_REG_BASE: usize = 0x2035_9000;
const HP_SYS_CLKRST_BASE: usize = 0x2058_7000;
const HP_ALIVE_SYS_BASE: usize = 0x2058_9000;

fn init_usb_otghs_clock_and_phy() -> Result<(), OnProbeError> {
    let cnnt = iomap(CNNT_SYS_REG_BASE, 0x1000)?;
    let hp_clkrst = iomap(HP_SYS_CLKRST_BASE, 0x1000)?;
    let hp_alive = iomap(HP_ALIVE_SYS_BASE, 0x1000)?;

    let read = |base: core::ptr::NonNull<u8>, offset: usize| {
        // SAFETY: all offsets are documented ESP32-S31 USB clock/PHY registers.
        unsafe { core::ptr::read_volatile(base.as_ptr().add(offset).cast::<u32>()) }
    };
    let write = |base: core::ptr::NonNull<u8>, offset: usize, value: u32| {
        // SAFETY: all offsets are documented ESP32-S31 USB clock/PHY registers.
        unsafe { core::ptr::write_volatile(base.as_ptr().add(offset).cast::<u32>(), value) }
    };

    let mut value = read(hp_clkrst, 0xAC);
    value |= 0b11;
    write(hp_clkrst, 0xAC, value);

    let mut value = read(cnnt, 0x30);
    value |= (1 << 23) | (1 << 27);
    write(cnnt, 0x30, value);

    // Let the DWC2 controller drive UTMI suspend and PLL control.
    let mut value = read(hp_alive, 0xB0);
    value &= !((1 << 0) | (1 << 2));
    write(hp_alive, 0xB0, value);

    // Host mode requires the 15k pulldowns on both USB data lines.
    let mut value = read(hp_alive, 0x24);
    value |= (1 << 2) | (1 << 3);
    write(hp_alive, 0x24, value);

    // Assert all USB resets, release PHY first, then release the controller.
    let mut value = read(cnnt, 0x30);
    value |= (1 << 29) | (1 << 30) | (1 << 31);
    write(cnnt, 0x30, value);
    value &= !(1 << 29);
    write(cnnt, 0x30, value);
    value &= !((1 << 30) | (1 << 31));
    write(cnnt, 0x30, value);
    axklib::time::busy_wait(core::time::Duration::from_micros(20));
    Ok(())
}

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
    init_usb_otghs_clock_and_phy()?;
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
    let info = BindingInfo::with_irq_id(Some(IrqId::new(IrqDomainId(u16::MAX), HwIrq(36))));
    let irq = super::register_usb_host_with_info_and_root_hub_speed(
        probe.into_platform_device(), DRIVER_NAME, host, info, Speed::High,
    )?;
    info!("[usb] ESP32-S31 OTG HS host registered irq={irq:?}");
    Ok(())
}
