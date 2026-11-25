use std::{env, error::Error, fs, net::IpAddr, path::PathBuf};

use geosite_rs::{domain::Type, Cidr, Domain, GeoIp, GeoIpList, GeoSite, GeoSiteList};

// PRIVATE entries from XTLS/Xray-rules-dat
const PRIVATE_DOMAINS: &[(Type, &str)] = &[
    (
        Type::Domain,
        "1.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.0.ip6.arpa",
    ),
    (Type::Domain, "10.in-addr.arpa"),
    (Type::Domain, "100.100.in-addr.arpa"),
    (Type::Domain, "100.51.198.in-addr.arpa"),
    (Type::Domain, "101.100.in-addr.arpa"),
    (Type::Domain, "102.100.in-addr.arpa"),
    (Type::Domain, "103.100.in-addr.arpa"),
    (Type::Domain, "104.100.in-addr.arpa"),
    (Type::Domain, "105.100.in-addr.arpa"),
    (Type::Domain, "106.100.in-addr.arpa"),
    (Type::Domain, "107.100.in-addr.arpa"),
    (Type::Domain, "108.100.in-addr.arpa"),
    (Type::Domain, "109.100.in-addr.arpa"),
    (Type::Domain, "110.100.in-addr.arpa"),
    (Type::Domain, "111.100.in-addr.arpa"),
    (Type::Domain, "112.100.in-addr.arpa"),
    (Type::Domain, "113.0.203.in-addr.arpa"),
    (Type::Domain, "113.100.in-addr.arpa"),
    (Type::Domain, "114.100.in-addr.arpa"),
    (Type::Domain, "115.100.in-addr.arpa"),
    (Type::Domain, "116.100.in-addr.arpa"),
    (Type::Domain, "117.100.in-addr.arpa"),
    (Type::Domain, "118.100.in-addr.arpa"),
    (Type::Domain, "119.100.in-addr.arpa"),
    (Type::Domain, "120.100.in-addr.arpa"),
    (Type::Domain, "121.100.in-addr.arpa"),
    (Type::Domain, "122.100.in-addr.arpa"),
    (Type::Domain, "123.100.in-addr.arpa"),
    (Type::Domain, "124.100.in-addr.arpa"),
    (Type::Domain, "125.100.in-addr.arpa"),
    (Type::Domain, "126.100.in-addr.arpa"),
    (Type::Domain, "127.100.in-addr.arpa"),
    (Type::Domain, "127.in-addr.arpa"),
    (Type::Domain, "16.172.in-addr.arpa"),
    (Type::Domain, "168.192.in-addr.arpa"),
    (Type::Domain, "17.172.in-addr.arpa"),
    (Type::Domain, "18.172.in-addr.arpa"),
    (Type::Domain, "19.172.in-addr.arpa"),
    (Type::Domain, "2.0.192.in-addr.arpa"),
    (Type::Domain, "20.172.in-addr.arpa"),
    (Type::Domain, "21.172.in-addr.arpa"),
    (Type::Domain, "22.172.in-addr.arpa"),
    (Type::Domain, "23.172.in-addr.arpa"),
    (Type::Domain, "24.172.in-addr.arpa"),
    (Type::Domain, "25.172.in-addr.arpa"),
    (Type::Domain, "254.169.in-addr.arpa"),
    (Type::Domain, "255.255.255.255.in-addr.arpa"),
    (Type::Domain, "26.172.in-addr.arpa"),
    (Type::Domain, "27.172.in-addr.arpa"),
    (Type::Domain, "28.172.in-addr.arpa"),
    (Type::Domain, "29.172.in-addr.arpa"),
    (Type::Domain, "30.172.in-addr.arpa"),
    (Type::Domain, "31.172.in-addr.arpa"),
    (Type::Domain, "64.100.in-addr.arpa"),
    (Type::Domain, "65.100.in-addr.arpa"),
    (Type::Domain, "66.100.in-addr.arpa"),
    (Type::Domain, "67.100.in-addr.arpa"),
    (Type::Domain, "68.100.in-addr.arpa"),
    (Type::Domain, "69.100.in-addr.arpa"),
    (Type::Domain, "70.100.in-addr.arpa"),
    (Type::Domain, "71.100.in-addr.arpa"),
    (Type::Domain, "72.100.in-addr.arpa"),
    (Type::Domain, "73.100.in-addr.arpa"),
    (Type::Domain, "74.100.in-addr.arpa"),
    (Type::Domain, "75.100.in-addr.arpa"),
    (Type::Domain, "76.100.in-addr.arpa"),
    (Type::Domain, "77.100.in-addr.arpa"),
    (Type::Domain, "78.100.in-addr.arpa"),
    (Type::Domain, "79.100.in-addr.arpa"),
    (Type::Domain, "8.b.d.0.1.0.0.2.ip6.arpa"),
    (Type::Domain, "8.e.f.ip6.arpa"),
    (Type::Domain, "80.100.in-addr.arpa"),
    (Type::Domain, "81.100.in-addr.arpa"),
    (Type::Domain, "82.100.in-addr.arpa"),
    (Type::Domain, "83.100.in-addr.arpa"),
    (Type::Domain, "84.100.in-addr.arpa"),
    (Type::Domain, "85.100.in-addr.arpa"),
    (Type::Domain, "86.100.in-addr.arpa"),
    (Type::Domain, "87.100.in-addr.arpa"),
    (Type::Domain, "88.100.in-addr.arpa"),
    (Type::Domain, "89.100.in-addr.arpa"),
    (Type::Domain, "9.e.f.ip6.arpa"),
    (Type::Domain, "90.100.in-addr.arpa"),
    (Type::Domain, "91.100.in-addr.arpa"),
    (Type::Domain, "92.100.in-addr.arpa"),
    (Type::Domain, "93.100.in-addr.arpa"),
    (Type::Domain, "94.100.in-addr.arpa"),
    (Type::Domain, "95.100.in-addr.arpa"),
    (Type::Domain, "96.100.in-addr.arpa"),
    (Type::Domain, "97.100.in-addr.arpa"),
    (Type::Domain, "98.100.in-addr.arpa"),
    (Type::Domain, "99.100.in-addr.arpa"),
    (Type::Domain, "a.e.f.ip6.arpa"),
    (Type::Domain, "b.e.f.ip6.arpa"),
    (Type::Domain, "d.f.ip6.arpa"),
    (Type::Domain, "example"),
    (Type::Domain, "hiwifi.com"),
    (Type::Domain, "home.arpa"),
    (Type::Domain, "internal"),
    (Type::Domain, "invalid"),
    (Type::Domain, "kis.v2.scr.kaspersky-labs.com"),
    (Type::Domain, "lan"),
    (Type::Domain, "leike.cc"),
    (Type::Domain, "local"),
    (Type::Domain, "localdomain"),
    (Type::Domain, "localhost"),
    (Type::Domain, "localhost.ptlogin2.qq.com"),
    (Type::Domain, "localhost.sec.qq.com"),
    (Type::Domain, "my.router"),
    (Type::Domain, "peiluyou.com"),
    (Type::Domain, "phicomm.me"),
    (Type::Domain, "plex.direct"),
    (Type::Domain, "router.ctc"),
    (Type::Domain, "tendawifi.com"),
    (Type::Domain, "test"),
    (Type::Domain, "tplinkwifi.net"),
    (Type::Domain, "ts.net"),
    (Type::Domain, "zte.home"),
    (Type::Full, "asusrouter.com"),
    (Type::Full, "instant.arubanetworks.com"),
    (Type::Full, "local.adguard.org"),
    (Type::Full, "localhost.weixin.qq.com"),
    (Type::Full, "localhost.work.weixin.qq.com"),
    (Type::Full, "miwifi.com"),
    (Type::Full, "oasisauth.h3c.com"),
    (Type::Full, "router.asus.com"),
    (Type::Full, "routerlogin.com"),
    (Type::Full, "setmeup.arubanetworks.com"),
    (Type::Full, "tplogin.cn"),
    (Type::Full, "www.asusrouter.com"),
    (Type::Full, "www.miwifi.com"),
    (Type::Full, "www.routerlogin.com"),
    (Type::Regex, "^[a-z]([a-z0-9-]{0,61}[a-z0-9])?$"),
];

const PRIVATE_CIDRS: &[&str] = &[
    "0.0.0.0/8",
    "10.0.0.0/8",
    "100.64.0.0/10",
    "127.0.0.0/8",
    "169.254.0.0/16",
    "172.16.0.0/12",
    "192.0.0.0/29",
    "192.0.0.8/31",
    "192.0.0.10/32",
    "192.0.0.170/31",
    "192.0.2.0/24",
    "192.52.193.0/24",
    "192.88.99.2/32",
    "192.168.0.0/16",
    "198.18.0.0/15",
    "198.51.100.0/24",
    "203.0.113.0/24",
    "224.0.0.0/3",
    "::/127",
    "64:ff9b::/96",
    "64:ff9b:1::/48",
    "100::/63",
    "2001::/32",
    "2001:1::1/128",
    "2001:1::2/127",
    "2001:2::/48",
    "2001:3::/32",
    "2001:20::/27",
    "2001:db8::/32",
    "2002::/16",
    "3fff::/20",
    "5f00::/16",
    "fc00::/7",
    "fe80::/10",
    "ff00::/8",
];

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=build.rs");
    let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR is set by Cargo"));

    let domains = PRIVATE_DOMAINS
        .iter()
        .map(|&(kind, value)| Domain {
            r#type: kind as i32,
            value: value.into(),
            attribute: Vec::new(),
        })
        .collect();
    let cidrs = PRIVATE_CIDRS
        .iter()
        .copied()
        .map(parse_cidr)
        .collect::<Result<Vec<_>, _>>()?;
    let geosite = GeoSiteList {
        entry: vec![GeoSite {
            country_code: "PRIVATE".into(),
            domain: domains,
        }],
    };
    let geoip = GeoIpList {
        entry: vec![GeoIp {
            country_code: "PRIVATE".into(),
            cidr: cidrs,
            reverse_match: false,
        }],
    };
    fs::write(
        out_dir.join("geosite.dat"),
        geosite_rs::encode_geosite(geosite),
    )?;
    fs::write(out_dir.join("geoip.dat"), geosite_rs::encode_geoip(geoip))?;
    Ok(())
}

fn parse_cidr(value: &str) -> Result<Cidr, Box<dyn Error>> {
    let (address, prefix) = value
        .split_once('/')
        .ok_or_else(|| format!("missing CIDR prefix: {value}"))?;
    let prefix = prefix.parse::<u32>()?;
    let ip = match address.parse::<IpAddr>()? {
        IpAddr::V4(ip) if prefix <= 32 => ip.octets().to_vec(),
        IpAddr::V6(ip) if prefix <= 128 => ip.octets().to_vec(),
        _ => return Err(format!("invalid CIDR prefix: {value}").into()),
    };
    Ok(Cidr { ip, prefix })
}
