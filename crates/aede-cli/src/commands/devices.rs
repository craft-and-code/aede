//! Explicit discovery and finite playback on one LAN audio device.

use std::net::Ipv4Addr;

use aede_devices::{CastOptions, DeviceProtocol};

use super::Res;
use crate::args::Args;
use crate::ui::{self, Table};

fn bind(args: &Args) -> Result<Ipv4Addr, String> {
    args.value("bind")
        .ok_or("select this machine's LAN IPv4 address with --bind")?
        .parse()
        .map_err(|_| "--bind must be a literal IPv4 address".into())
}

fn options(args: &Args) -> Result<CastOptions, String> {
    let protocol = match args.value("protocol") {
        Some("slimproto") => DeviceProtocol::Slimproto,
        Some("upnp") => DeviceProtocol::Upnp,
        Some("openhome") => DeviceProtocol::Openhome,
        Some("googlecast") => DeviceProtocol::Googlecast,
        _ => return Err("--protocol must be slimproto, upnp, openhome or googlecast".into()),
    };
    let port = if args.has("port") {
        Some(
            args.value("port")
                .ok_or("--port needs a value")?
                .parse::<u16>()
                .map_err(|_| "--port needs a non-zero TCP port")?,
        )
    } else {
        None
    };
    let options = CastOptions {
        bind: bind(args)?,
        protocol,
        device: args
            .value("device")
            .ok_or("--device needs the player IP or device-description URL")?
            .into(),
        port,
        replace: args.has("replace"),
        volume: if args.has("device-volume") {
            Some(
                args.value("device-volume")
                    .ok_or("--device-volume needs a percentage")?
                    .parse::<u8>()
                    .map_err(|_| "--device-volume must be an integer between 0 and 100")?,
            )
        } else {
            None
        },
        certificate_sha256: if args.has("device-certificate") {
            Some(
                args.value("device-certificate")
                    .ok_or("--device-certificate needs a SHA-256 value")?
                    .to_owned(),
            )
        } else {
            None
        },
    };
    options.validate()?;
    Ok(options)
}

pub fn devices(args: &Args) -> Res {
    if !args.positionals.is_empty() {
        return Err("aede devices only lists discovered LAN audio devices".into());
    }
    let bind = bind(args)?;
    for option in ["protocol", "device"] {
        if args.has(option) && args.value(option).is_none() {
            return Err(format!("--{option} needs a value").into());
        }
    }
    let devices = match args.value("protocol") {
        Some("googlecast") => {
            if let Some(device) = args.value("device") {
                let pin = aede_devices::inspect_cast_certificate(bind, device)?;
                println!("Observed receiver certificate SHA-256: {pin}");
                println!(
                    "Verify this endpoint on a trusted LAN before using --device-certificate; this does not pair or trust it automatically."
                );
                return Ok(());
            }
            aede_devices::discover_cast(bind)?
        }
        None => {
            if args.has("device") {
                return Err("--device on discovery requires --protocol googlecast for certificate inspection".into());
            }
            aede_devices::discover(bind)?
        }
        _ => {
            return Err(
                "discovery --protocol only accepts googlecast; omit it for UPnP/OpenHome".into(),
            );
        }
    };
    println!("{}", ui::section("Network audio devices"));
    if devices.is_empty() {
        println!("  no selected-protocol audio device answered on this interface");
    } else {
        let mut table = Table::new(&["Device", "Protocols", "Endpoint"]);
        for device in devices {
            table.push(vec![
                ui::literal(&device.name),
                device.protocols.join(", "),
                device.location,
            ]);
        }
        print!("{}", table.render());
    }
    Ok(())
}

pub fn cast(args: &Args) -> Res {
    let options = options(args)?;
    if args.has("dsp-profile") && args.value("dsp-profile").is_none() {
        return Err("--dsp-profile needs a file path".into());
    }
    if args.value("original").is_some() {
        return Err("--original takes no value".into());
    }
    if args.has("original") && args.has("dsp-profile") {
        return Err("--original cannot apply --dsp-profile".into());
    }
    let paths = super::play::selected_paths(args)?;
    if !args.has("dsp-profile") {
        println!("Casting {} original audio occurrence(s)", paths.len());
        aede_devices::cast(options, paths).map_err(Into::into)
    } else {
        let profile = args
            .value("dsp-profile")
            .map(|path| aede_audio::playback::PlaybackProfile::load(std::path::Path::new(path)))
            .transpose()?
            .unwrap_or_else(aede_audio::playback::PlaybackProfile::neutral);
        println!(
            "Rendering {} occurrence(s) through float64 DSP to WAV with admitted source precision",
            paths.len()
        );
        aede_devices::cast_dsp(options, paths, profile).map_err(Into::into)
    }
}

#[cfg(test)]
#[path = "devices_tests.rs"]
mod tests;
