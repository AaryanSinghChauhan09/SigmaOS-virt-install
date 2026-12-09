//! virt-install CLI model.
//!
//! Parses the common virt-install invocation surface into an
//! InstallSpec: name/memory/vcpus/disk/network/graphics/install
//! source (cdrom/network/pxe/osinfo), plus generated libvirt-ish
//! domain XML skeleton for downstream tooling.

use std::collections::BTreeMap;

/// Where the guest OS comes from.
#[derive(Debug, Clone, PartialEq)]
pub enum InstallSource {
    /// --cdrom PATH or ISO URL.
    Cdrom(String),
    /// --pxe (network boot).
    Pxe,
    /// --location URL (network install tree).
    Location(String),
    /// --import existing disk.
    Import,
    /// --osinfo NAME/ID.
    OsInfo(String),
    /// --boot INST (e.g. hd,network,cdrom order).
    BootOrder(Vec<String>),
}

/// Disk specification.
#[derive(Debug, Clone, PartialEq)]
pub struct DiskSpec {
    /// Path or volume name; None = new blank disk.
    pub path: Option<String>,
    /// Size in GiB (or parsed from --disk size=).
    pub size_gib: u64,
    /// bus: virtio|sata|ide|scsi|usb.
    pub bus: String,
    /// Format: qcow2|raw|vmdk…
    pub format: Option<String>,
    /// pool name for --disk pool=.
    pub pool: Option<String>,
}

/// Network interface spec.
#[derive(Debug, Clone, PartialEq)]
pub struct NetSpec {
    pub model: Option<String>,  // virtio|e1000|rtl8139
    pub source: Option<String>, // bridge|network name
    pub mac: Option<String>,
    pub type_: String, // network|bridge|user|direct
}

/// Graphics spec.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphicsSpec {
    pub type_: String, // vnc|spice|none|egl-headless
    pub port: Option<u16>,
    pub listen: Option<String>,
    pub password: Option<String>,
}

/// Full install specification.
#[derive(Debug, Clone, Default)]
pub struct InstallSpec {
    pub name: Option<String>,
    pub memory_mb: Option<u64>,
    pub vcpus: Option<u32>,
    pub source: Option<InstallSource>,
    pub disks: Vec<DiskSpec>,
    pub networks: Vec<NetSpec>,
    pub graphics: Option<GraphicsSpec>,
    pub os_variant: Option<String>,
    pub unattended: bool,
    pub dry_run: bool,
    /// Extra --extra-args key=val pairs.
    pub extra_args: BTreeMap<String, String>,
    /// --print-xml / --print-step output request.
    pub print_xml: bool,
    pub print_step: Option<String>,
    /// --check path for unattended validation.
    pub check_only: bool,
    /// --reinstall / --force flags.
    pub force: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum ParseError {
    UnknownArg(String),
    MissingValue(String),
    BadNumber { arg: String, val: String },
    BadDiskSpec(String),
}

/// Parse `virt-install` argv (excluding argv[0]).
pub fn parse_args(args: &[String]) -> Result<InstallSpec, ParseError> {
    let mut spec = InstallSpec::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let take = |i: &mut usize| -> Result<String, ParseError> {
            *i += 1;
            args.get(*i)
                .cloned()
                .ok_or(ParseError::MissingValue(args[*i - 1].clone()))
        };
        match a {
            "--name" | "-n" => spec.name = Some(take(&mut i)?),
            "--memory" | "-m" => {
                let v = take(&mut i)?;
                spec.memory_mb = Some(parse_mem(&v)?);
            }
            "--vcpus" | "-v" => {
                let v = take(&mut i)?;
                spec.vcpus = Some(v.parse().map_err(|_| ParseError::BadNumber {
                    arg: a.into(),
                    val: v,
                })?);
            }
            "--cdrom" | "-c" => spec.source = Some(InstallSource::Cdrom(take(&mut i)?)),
            "--pxe" => spec.source = Some(InstallSource::Pxe),
            "--location" | "-l" => spec.source = Some(InstallSource::Location(take(&mut i)?)),
            "--import" => spec.source = Some(InstallSource::Import),
            "--osinfo" => spec.source = Some(InstallSource::OsInfo(take(&mut i)?)),
            "--os-variant" => spec.os_variant = Some(take(&mut i)?),
            "--disk" | "-d" => spec.disks.push(parse_disk(&take(&mut i)?)?),
            "--network" | "--net" => spec.networks.push(parse_net(&take(&mut i)?)?),
            "--graphics" => spec.graphics = Some(parse_graphics(&take(&mut i)?)?),
            "--unattended" => spec.unattended = true,
            "--dry-run" => spec.dry_run = true,
            "--print-xml" => spec.print_xml = true,
            "--print-step" => spec.print_step = Some(take(&mut i)?),
            "--check" => spec.check_only = true,
            "--reinstall" | "--force" => spec.force = true,
            "--boot" => {
                let v = take(&mut i)?;
                spec.source = Some(InstallSource::BootOrder(
                    v.split(',').map(String::from).collect(),
                ));
            }
            "--extra-args" => {
                let v = take(&mut i)?;
                for kv in v.split_whitespace() {
                    if let Some((k, val)) = kv.split_once('=') {
                        spec.extra_args.insert(k.to_string(), val.to_string());
                    }
                }
            }
            "--autostart" | "--noautoconsole" | "--wait" | "-w" | "--nographics"
            | "--graphics=none" => {
                // tolerated flags with no model impact yet
                if a == "--graphics=none" {
                    spec.graphics = Some(GraphicsSpec {
                        type_: "none".into(),
                        port: None,
                        listen: None,
                        password: None,
                    });
                }
            }
            s if s.starts_with('-') => return Err(ParseError::UnknownArg(s.to_string())),
            _ => return Err(ParseError::UnknownArg(a.to_string())),
        }
        i += 1;
    }
    Ok(spec)
}

fn parse_mem(s: &str) -> Result<u64, ParseError> {
    let (num, mult) = if let Some(x) = s.strip_suffix('G') {
        (x, 1024)
    } else if let Some(x) = s.strip_suffix('M') {
        (x, 1)
    } else {
        (s, 1)
    };
    let n: u64 = num.parse().map_err(|_| ParseError::BadNumber {
        arg: "--memory".into(),
        val: s.into(),
    })?;
    Ok(n * mult)
}

fn parse_disk(spec: &str) -> Result<DiskSpec, ParseError> {
    // forms: size=10,path=/x,bus=virtio | /path/to.qcow2,size=10 | size=10 (new disk)
    let mut d = DiskSpec {
        path: None,
        size_gib: 0,
        bus: "virtio".into(),
        format: None,
        pool: None,
    };
    for kv in spec.split(',') {
        if kv.is_empty() {
            continue;
        }
        match kv.split_once('=') {
            Some(("size", v)) => {
                let n: u64 = v
                    .trim_end_matches('G')
                    .parse()
                    .map_err(|_| ParseError::BadDiskSpec(spec.into()))?;
                d.size_gib = n;
            }
            Some(("path", v)) => d.path = Some(v.to_string()),
            Some(("bus", v)) => d.bus = v.to_string(),
            Some(("format", v)) => d.format = Some(v.to_string()),
            Some(("pool", v)) => d.pool = Some(v.to_string()),
            Some(("vol", v)) => d.path = Some(v.to_string()),
            None => {
                // bare token: treat as path
                if d.path.is_none()
                    && (kv.contains('/') || kv.ends_with(".img") || kv.ends_with(".qcow2"))
                {
                    d.path = Some(kv.to_string());
                } else if kv.chars().all(|c| c.is_ascii_digit()) {
                    d.size_gib = kv.parse().unwrap_or(0);
                } else {
                    d.path = Some(kv.to_string());
                }
            }
            _ => {}
        }
    }
    Ok(d)
}

fn parse_net(spec: &str) -> Result<NetSpec, ParseError> {
    // forms: network=default | bridge=br0 | user,model=virtio | none
    let mut n = NetSpec {
        model: None,
        source: None,
        mac: None,
        type_: "network".into(),
    };
    for kv in spec.split(',') {
        match kv.split_once('=') {
            Some(("network", v)) => {
                n.type_ = "network".into();
                n.source = Some(v.to_string());
            }
            Some(("bridge", v)) => {
                n.type_ = "bridge".into();
                n.source = Some(v.to_string());
            }
            Some(("user", _)) => {
                n.type_ = "user".into();
            }
            Some(("direct", _)) => {
                n.type_ = "direct".into();
            }
            Some(("model", v)) => n.model = Some(v.to_string()),
            Some(("mac", v)) => n.mac = Some(v.to_string()),
            None if kv == "none" => {
                n.type_ = "none".into();
            }
            None => {}
            _ => {}
        }
    }
    Ok(n)
}

fn parse_graphics(spec: &str) -> Result<GraphicsSpec, ParseError> {
    // vnc,listen=localhost,port=5900 | spice | none
    let mut g = GraphicsSpec {
        type_: "vnc".into(),
        port: None,
        listen: None,
        password: None,
    };
    for kv in spec.split(',') {
        match kv.split_once('=') {
            Some(("listen", v)) => g.listen = Some(v.to_string()),
            Some(("port", v)) => g.port = v.parse().ok(),
            Some(("password", v)) => g.password = Some(v.to_string()),
            None => g.type_ = kv.to_string(),
            _ => {}
        }
    }
    Ok(g)
}

/// Validation pass mirroring virt-install's sanity checks.
#[derive(Debug, Clone, PartialEq)]
pub enum Issue {
    /// No install source and not --import.
    NoInstallSource,
    /// --name missing.
    MissingName,
    /// No disk specified.
    NoDisk,
    /// Memory/vcpu zero or missing.
    MissingResources,
    /// --location without --osinfo variant detection possible.
    LocationNoOsVariant {
        location: String,
    },
    Warning(&'static str),
}

/// Validate a parsed spec; returns issues (empty = OK).
pub fn validate(spec: &InstallSpec) -> Vec<Issue> {
    let mut out = Vec::new();
    if spec.name.is_none() {
        out.push(Issue::MissingName);
    }
    if spec.source.is_none() {
        out.push(Issue::NoInstallSource);
    }
    if spec.disks.is_empty() {
        out.push(Issue::NoDisk);
    }
    if spec.memory_mb.is_none()
        || spec.memory_mb == Some(0)
        || spec.vcpus.is_none()
        || spec.vcpus == Some(0)
    {
        out.push(Issue::MissingResources);
    }
    if let Some(InstallSource::Location(u)) = &spec.source {
        if spec.os_variant.is_none() {
            out.push(Issue::LocationNoOsVariant {
                location: u.clone(),
            });
        }
    }
    out
}

/// Render a minimal libvirt domain XML for the install spec.
pub fn to_domain_xml(spec: &InstallSpec) -> String {
    let mut x = String::new();
    x.push_str("<domain type=\"kvm\">\n");
    x.push_str(&format!(
        "  <name>{}</name>\n",
        spec.name.as_deref().unwrap_or("guest")
    ));
    x.push_str("  <memory unit=\"MiB\">");
    x.push_str(&spec.memory_mb.unwrap_or(1024).to_string());
    x.push_str("</memory>\n");
    x.push_str(&format!("  <vcpu>{}</vcpu>\n", spec.vcpus.unwrap_or(1)));
    x.push_str("  <os>\n");
    match &spec.source {
        Some(InstallSource::Cdrom(p)) => {
            x.push_str("    <boot dev=\"cdrom\"/>\n");
            x.push_str(&format!(
                "    <disk type=\"file\" device=\"cdrom\"><source file=\"{p}\"/></disk>\n"
            ));
        }
        Some(InstallSource::Pxe) => x.push_str("    <boot dev=\"network\"/>\n"),
        Some(InstallSource::Location(_)) => x.push_str("    <boot dev=\"network\"/>\n"),
        _ => x.push_str("    <boot dev=\"hd\"/>\n"),
    }
    x.push_str("  </os>\n");
    x.push_str("  <devices>\n");
    for d in &spec.disks {
        x.push_str(&format!(
            "    <disk type=\"file\" device=\"disk\"><driver name=\"qemu\" type=\"{}\"/><source file=\"{}\"/><target dev=\"vda\" bus=\"{}\"/></disk>\n",
            d.format.as_deref().unwrap_or("qcow2"),
            d.path.as_deref().unwrap_or(""),
            d.bus
        ));
    }
    for n in &spec.networks {
        x.push_str(&format!(
            "    <interface type=\"{}\"><model type=\"{}\"/><source {}/></interface>\n",
            n.type_,
            n.model.as_deref().unwrap_or("virtio"),
            n.source
                .as_deref()
                .map(|s| format!("bridge=\"{s}\""))
                .unwrap_or_default()
        ));
    }
    if let Some(g) = &spec.graphics {
        x.push_str(&format!("    <graphics type=\"{}\"/>\n", g.type_));
    }
    x.push_str("  </devices>\n</domain>\n");
    x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_install() {
        let args: Vec<String> = [
            "--name",
            "vm1",
            "--memory",
            "2048",
            "--vcpus",
            "2",
            "--cdrom",
            "/iso/fedora.iso",
            "--disk",
            "size=20,bus=virtio",
            "--network",
            "bridge=br0,model=virtio",
            "--graphics",
            "vnc,port=5901",
            "--os-variant",
            "fedora40",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let spec = parse_args(&args).unwrap();
        assert_eq!(spec.name.as_deref(), Some("vm1"));
        assert_eq!(spec.memory_mb, Some(2048));
        assert_eq!(spec.vcpus, Some(2));
        assert!(matches!(spec.source, Some(InstallSource::Cdrom(_))));
        assert_eq!(spec.disks[0].size_gib, 20);
        assert_eq!(spec.networks[0].type_, "bridge");
        assert_eq!(spec.graphics.as_ref().unwrap().port, Some(5901));
        assert!(validate(&spec).is_empty());
    }

    #[test]
    fn parses_pxe_and_location() {
        let args: Vec<String> = ["--name", "n", "-m", "1G", "--pxe", "--disk", "size=10"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let spec = parse_args(&args).unwrap();
        assert!(matches!(spec.source, Some(InstallSource::Pxe)));
        assert_eq!(spec.memory_mb, Some(1024)); // 1G → 1024 MiB

        let args2: Vec<String> = [
            "--name",
            "n",
            "-m",
            "512",
            "--location",
            "https://x/y",
            "--disk",
            "size=5",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let spec2 = parse_args(&args2).unwrap();
        let issues = validate(&spec2);
        assert!(issues
            .iter()
            .any(|i| matches!(i, Issue::LocationNoOsVariant { .. })));
    }

    #[test]
    fn disk_forms() {
        assert_eq!(
            parse_disk("size=10,path=/var/lib/vms/d.qcow2,bus=sata,format=qcow2")
                .unwrap()
                .bus,
            "sata"
        );
        assert_eq!(
            parse_disk("/tmp/x.img").unwrap().path.as_deref(),
            Some("/tmp/x.img")
        );
        assert_eq!(parse_disk("size=32").unwrap().size_gib, 32);
        assert_eq!(
            parse_disk("pool=default,size=5").unwrap().pool.as_deref(),
            Some("default")
        );
    }

    #[test]
    fn validation_issues() {
        let spec = InstallSpec::default();
        let issues = validate(&spec);
        assert!(issues.contains(&Issue::MissingName));
        assert!(issues.contains(&Issue::NoInstallSource));
        assert!(issues.contains(&Issue::NoDisk));
        assert!(issues.contains(&Issue::MissingResources));
    }

    #[test]
    fn domain_xml_renders() {
        let args: Vec<String> = [
            "--name",
            "vm",
            "--memory",
            "1024",
            "--vcpus",
            "1",
            "--cdrom",
            "/iso/x.iso",
            "--disk",
            "size=10,path=/d.qcow2",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let spec = parse_args(&args).unwrap();
        let xml = to_domain_xml(&spec);
        assert!(xml.contains("<name>vm</name>"));
        assert!(xml.contains("cdrom"));
        assert!(xml.contains("/iso/x.iso"));
        assert!(xml.contains("bus=\"virtio\""));
    }

    #[test]
    fn unknown_and_missing_args() {
        assert!(matches!(
            parse_args(&["--bogus".to_string()]),
            Err(ParseError::UnknownArg(_))
        ));
        assert!(matches!(
            parse_args(&["--name".to_string()]),
            Err(ParseError::MissingValue(_))
        ));
        assert!(matches!(
            parse_args(&["--memory".to_string(), "abc".to_string()]),
            Err(ParseError::BadNumber { .. })
        ));
    }
}
