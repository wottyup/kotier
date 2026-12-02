use rand::Rng;

const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const STANDARD: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const CHARSET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789*&#$!";

fn encode_bytes(input: &[u8]) -> String {
    let mut result = String::new();
    let mut buffer = 0u32;
    let mut bits = 0;
    for byte in input {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            result.push(ALPHABET[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 { result.push(ALPHABET[((buffer << (5 - bits)) & 31) as usize] as char); }
    result
}

fn decode_bytes(input: &str, alphabet: &[u8]) -> Option<Vec<u8>> {
    let mut result = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0;
    for byte in input.bytes() {
        let value = alphabet.iter().position(|candidate| *candidate == byte)? as u32;
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            result.push(((buffer >> bits) & 255) as u8);
        }
    }
    Some(result)
}

pub fn encode(network: &str, password: &str) -> Result<String, String> {
    let network = network.strip_prefix("QtET-OneClick-").unwrap_or(network);
    if network.len() != 7 || !network.starts_with("QE") || password.len() != 8 { return Err("联机码参数无效".into()); }
    let id = encode_bytes(network.as_bytes());
    let secret = encode_bytes(password.as_bytes());
    Ok(format!("{}-{}-{}-{}-{}-{}", &id[..4], &id[4..8], &id[8..12], &secret[..5], &secret[5..10], &secret[10..13]))
}

pub fn generate() -> Result<(String, String, String), String> {
    let mut random = rand::thread_rng();
    for _ in 0..256 {
        let id: String = (0..5).map(|_| CHARSET[random.gen_range(0..CHARSET.len())] as char).collect();
        let password: String = (0..8).map(|_| CHARSET[random.gen_range(0..CHARSET.len())] as char).collect();
        let network = format!("QtET-OneClick-QE{id}");
        let code = encode(&network, &password)?;
        if code.bytes().all(|byte| byte == b'-' || STANDARD.contains(&byte)) { return Ok((network, password, code)); }
    }
    Err("生成联机码失败".into())
}

pub fn decode(code: &str) -> Result<(String, String), String> {
    let clean: String = code.bytes().filter(|byte| byte.is_ascii_alphanumeric()).map(|byte| (byte as char).to_ascii_uppercase()).collect();
    if clean.len() != 25 { return Err("联机码格式无效".into()); }
    for alphabet in [STANDARD, ALPHABET] {
        let id = decode_bytes(&clean[..12], alphabet);
        let password = decode_bytes(&clean[12..], alphabet);
        if let (Some(id), Some(password)) = (id, password) {
            if id.len() == 7 && password.len() == 8 && id.starts_with(b"QE") {
                return Ok((format!("QtET-OneClick-{}", String::from_utf8_lossy(&id)), String::from_utf8_lossy(&password).into_owned()));
            }
        }
    }
    Err("联机码无效".into())
}
