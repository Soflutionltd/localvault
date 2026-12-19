//! A blank computer cannot issue an owner's pairing token. Its QR instead
//! identifies a temporary encrypted return channel for a phone-authorized token.
use super::*;
use sha2::{Digest, Sha256};

const KIND: &str = "localvault.link-request.v1";
const PROTOCOL: &[u8] = b"localvault/link-request/1";
const LIFETIME: Duration = Duration::from_secs(180);
const LIMIT: usize = 8192;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkRequest {
    kind: String,
    endpoint: String,
    nonce: String,
    name: String,
    expires: u64,
    addresses: Vec<std::net::SocketAddr>,
}

pub struct LinkListener {
    endpoint: Endpoint,
    request: LinkRequest,
    started: Instant,
}

impl LinkRequest {
    pub fn parse(raw: &str) -> Result<Self> {
        if raw.len() > LIMIT {
            return Err(Error::BadToken);
        }
        let request: Self = serde_json::from_str(raw).map_err(|_| Error::BadToken)?;
        let now = unix_now()?;
        if request.kind != KIND
            || request.expires <= now
            || request.expires > now + LIFETIME.as_secs() + 30
            || request.name.trim().is_empty()
            || request.name.len() > 160
            || request.name.chars().any(char::is_control)
            || request.addresses.is_empty()
            || request.addresses.len() > 6
            || request.endpoint.parse::<EndpointId>().is_err()
            || decode_public_key(&request.nonce).is_err()
        {
            return Err(Error::BadToken);
        }
        Ok(request)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn code(&self) -> String {
        comparison_code(&self.endpoint, &self.nonce)
    }

    // Only the matching temporary endpoint can terminate the encrypted connection.
    // The short comparison code is never accepted as a credential.
    pub async fn reply(&self, phone: &Node, payload: &str) -> Result<()> {
        if unix_now()? >= self.expires
            || payload.len() > LIMIT
            || parse_pairing_payload(payload)?.endpoint_id != phone.endpoint_id()
        {
            return Err(Error::BadToken);
        }
        let mut addr = EndpointAddr::from(
            self.endpoint
                .parse::<EndpointId>()
                .map_err(|_| Error::BadToken)?,
        );
        for address in &self.addresses {
            addr = addr.with_ip_addr(*address);
        }
        tokio::time::timeout(CONNECT_TIMEOUT, async {
            let conn = phone
                .inner
                .endpoint
                .connect(addr, PROTOCOL)
                .await
                .map_err(net)?;
            let (mut send, mut recv) = conn.open_bi().await.map_err(net)?;
            if unix_now()? >= self.expires {
                return Err(Error::BadToken);
            }
            send.write_all(self.nonce.as_bytes()).await.map_err(net)?;
            send.write_all(payload.as_bytes()).await.map_err(net)?;
            send.finish().map_err(net)?;
            let mut ack = [0; 1];
            recv.read_exact(&mut ack).await.map_err(net)?;
            if ack != [1] {
                return Err(Error::Untrusted);
            }
            Ok(())
        })
        .await
        .map_err(|_| net("Link request timed out"))?
    }
}

fn comparison_code(endpoint: &str, nonce: &str) -> String {
    let digest = Sha256::new()
        .chain_update(PROTOCOL)
        .chain_update(endpoint)
        .chain_update(nonce)
        .finalize();
    let number = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 1_000_000;
    format!("{:03} {:03}", number / 1000, number % 1000)
}

pub fn pairing_code(raw: &str) -> Result<String> {
    let pairing = parse_pairing_payload(raw)?;
    Ok(comparison_code(&pairing.endpoint_id, &pairing.token))
}

impl LinkListener {
    pub async fn bind(name: String) -> Result<Self> {
        let endpoint = Endpoint::builder(presets::Minimal)
            .relay_mode(RelayMode::Disabled)
            .alpns(vec![PROTOCOL.to_vec()])
            .bind()
            .await
            .map_err(net)?;
        let addresses = select_pairing_addrs(&endpoint.addr())
            .iter()
            .filter_map(|s| s.parse().ok())
            .collect();
        let request = LinkRequest {
            kind: KIND.into(),
            endpoint: endpoint.id().to_string(),
            nonce: random_token()?,
            name,
            expires: unix_now()? + LIFETIME.as_secs(),
            addresses,
        };
        Ok(Self {
            endpoint,
            request,
            started: Instant::now(),
        })
    }

    pub fn display(&self) -> Result<(String, String)> {
        let qr = serde_json::to_string(&self.request).map_err(|_| Error::Protocol)?;
        LinkRequest::parse(&qr)?;
        Ok((qr, self.request.code()))
    }

    pub async fn receive(self) -> Result<String> {
        let remaining = LIFETIME.saturating_sub(self.started.elapsed());
        tokio::time::timeout(remaining, async {
            loop {
                let incoming = self.endpoint.accept().await.ok_or(Error::Locked)?;
                let attempt = async {
                    let conn = incoming.await.map_err(net)?;
                    let (mut send, mut recv) = conn.accept_bi().await.map_err(net)?;
                    let bytes = recv
                        .read_to_end(LIMIT + self.request.nonce.len())
                        .await
                        .map_err(net)?;
                    let raw = bytes
                        .strip_prefix(self.request.nonce.as_bytes())
                        .ok_or(Error::BadToken)?;
                    let payload = std::str::from_utf8(raw).map_err(|_| Error::Protocol)?;
                    let pairing = parse_pairing_payload(payload)?;
                    if pairing.endpoint_id != conn.remote_id().to_string()
                        || unix_now()? >= self.request.expires
                    {
                        return Err(Error::Untrusted);
                    }
                    send.write_all(&[1]).await.map_err(net)?;
                    send.finish().map_err(net)?;
                    let _ = tokio::time::timeout(Duration::from_secs(1), send.stopped()).await;
                    Ok::<_, Error>(payload.to_owned())
                };
                if let Ok(Ok(payload)) = tokio::time::timeout(Duration::from_secs(6), attempt).await
                {
                    return Ok(payload);
                }
            }
        })
        .await
        .map_err(|_| Error::BadToken)?
    }
}
