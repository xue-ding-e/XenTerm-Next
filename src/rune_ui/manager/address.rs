//! Recognise a connection address as data. This parser never invokes a shell,
//! consumes passwords, or accepts an initial command.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Address {
    pub page: ProtocolPage,
    pub user: String,
    pub host: String,
    pub port: u16,
}

fn scheme(prefix: &str) -> Option<ProtocolPage> {
    [
        ProtocolPage::Ssh,
        ProtocolPage::Rdp,
        ProtocolPage::Telnet,
        ProtocolPage::Vnc,
    ]
    .into_iter()
    .find(|p| p.id().eq_ignore_ascii_case(prefix))
}

fn number(value: &str) -> Option<u16> {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<u16>().ok().filter(|p| *p > 0)
}

pub(super) fn parse(input: &str) -> Option<Address> {
    if input.len() > 512 || input.chars().any(char::is_control) {
        return None;
    }
    let trimmed = input.trim();
    let (page, authority, flag) = if let Some((key, address)) = trimmed.split_once("://") {
        (scheme(key)?, address, None)
    } else {
        let words = trimmed.split_whitespace().collect::<Vec<_>>();
        match words.as_slice() {
            [key, address] => (scheme(key)?, *address, None),
            [key, "-p", port, address] | [key, address, "-p", port]
                if key.eq_ignore_ascii_case("ssh") =>
            {
                (ProtocolPage::Ssh, *address, Some(number(port)?))
            }
            [address] if address.contains('@') => (ProtocolPage::Ssh, *address, None),
            _ => return None,
        }
    };
    let (user, host_port) = match authority.split_once('@') {
        None => ("", authority),
        Some((u, h))
            if !u.is_empty()
                && !u.starts_with('-')
                && u.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.' | '\\')) =>
        {
            (u, h)
        }
        _ => return None,
    };
    let (host, port) = if let Some(ipv6) = host_port.strip_prefix('[') {
        let (host, suffix) = ipv6.split_once(']')?;
        host.parse::<std::net::Ipv6Addr>().ok()?;
        (
            host,
            if suffix.is_empty() {
                None
            } else {
                Some(number(suffix.strip_prefix(':')?)?)
            },
        )
    } else if host_port.parse::<std::net::Ipv6Addr>().is_ok() {
        (host_port, None)
    } else if let Some((h, port)) = host_port.split_once(':') {
        (h, Some(number(port)?))
    } else {
        (host_port, None)
    };
    if (flag.is_some() && port.is_some()) || !crate::config::validation::is_valid_hostname(host) {
        return None;
    }
    let default = match page {
        ProtocolPage::Ssh => 22,
        ProtocolPage::Telnet => 23,
        ProtocolPage::Vnc => 5900,
        ProtocolPage::Rdp => 3389,
        ProtocolPage::Forward => return None,
    };
    Some(Address {
        page,
        user: user.to_owned(),
        host: host.to_owned(),
        port: port.or(flag).unwrap_or(default),
    })
}

impl State {
    pub(super) fn address_draft(&self) -> Option<Address> {
        let info = parse(&self.session_search.text)?;
        (info.page == self.protocol_page).then_some(info)
    }
    pub(super) fn new_from_search(&mut self) {
        let info = self.address_draft();
        self.open_connection_editor();
        if let Some(addr) = info {
            self.prefill_destination(&addr.host, &addr.user, addr.port);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_complete_addresses_offer_a_draft() {
        for (address, page, port) in [
            ("ssh demo@example.org", ProtocolPage::Ssh, 22),
            ("demo@[2001:db8::1]:2222", ProtocolPage::Ssh, 2222),
            ("ssh -p 8022 demo@host", ProtocolPage::Ssh, 8022),
            ("vnc://192.0.2.1", ProtocolPage::Vnc, 5900),
            (r"rdp LAB\demo@host", ProtocolPage::Rdp, 3389),
            ("telnet [::1]", ProtocolPage::Telnet, 23),
        ] {
            let info = parse(address).unwrap();
            assert_eq!((info.page, info.port), (page, port));
        }
        for input in [
            "",
            "demo",
            "ssh :22",
            "ssh user@host:-1",
            "ssh name:p@host",
            "ssh user@host date",
            "ssh user@host\nls",
            "ssh -p 23 user@host:24",
            "ssh://host/path",
            "ssh user@host:65536",
            "ssh user@host:0",
            "ssh demo@a@b",
            "ssh @host",
            "ssh -x",
            "ftp://host",
        ] {
            assert!(parse(input).is_none(), "{input:?}");
        }
    }
}
