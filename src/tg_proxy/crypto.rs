//! Криптография MTProto obfuscated2, разбор handshake, генерация relay init,
//! `MsgSplitter` для границ фреймов WebSocket и упаковка пакетов для HTTP/2.

use aes::Aes256;
use ctr::cipher::{KeyIvInit, StreamCipher};
use ctr::Ctr128BE;
use rand_core::{OsRng, RngCore};
use sha2::{Digest, Sha256};

pub const HANDSHAKE_LEN: usize = 64;
pub const SKIP_LEN: usize = 8;
pub const PREKEY_LEN: usize = 32;
pub const IV_LEN: usize = 16;
pub const PROTO_TAG_POS: usize = 56;
pub const DC_IDX_POS: usize = 60;

pub const PROTO_TAG_ABRIDGED: [u8; 4] = [0xEF, 0xEF, 0xEF, 0xEF];
pub const PROTO_TAG_INTERMEDIATE: [u8; 4] = [0xEE, 0xEE, 0xEE, 0xEE];
pub const PROTO_TAG_SECURE: [u8; 4] = [0xDD, 0xDD, 0xDD, 0xDD];

pub const MAX_H2_PACKET: usize = 4 * 1024 * 1024;
pub const MAX_PLAIN_PADDING: usize = 256;
const MAX_SPLITTER_PACKET: usize = 16 * 1024 * 1024;

const RESERVED_STARTS: &[[u8; 4]] = &[
    *b"HEAD",
    *b"POST",
    *b"GET ",
    *b"OPTI",
    [0xEE, 0xEE, 0xEE, 0xEE],
    [0xDD, 0xDD, 0xDD, 0xDD],
    [0x16, 0x03, 0x01, 0x02],
];

type Aes256Ctr = Ctr128BE<Aes256>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedHandshake {
    pub dc: u16,
    pub is_media: bool,
    pub is_test_dc: bool,
    pub proto_tag: [u8; 4],
    pub dec_prekey_iv: [u8; 48],
}

impl ParsedHandshake {
    pub fn dc_idx(&self) -> i16 {
        let base = if self.is_test_dc {
            (self.dc + 10000) as i16
        } else {
            self.dc as i16
        };
        if self.is_media {
            -base
        } else {
            base
        }
    }
}

pub fn normalize_secret_hex(secret_hex: &str) -> Result<String, String> {
    let bytes = decode_secret_hex(secret_hex)?;
    let mut s = String::with_capacity(32);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    Ok(s)
}

pub fn decode_secret_hex(secret_hex: &str) -> Result<[u8; 16], String> {
    let clean = secret_hex.trim().to_lowercase();
    let clean = clean
        .strip_prefix("dd")
        .filter(|s| s.len() == 32)
        .unwrap_or(&clean);
    if clean.len() != 32 {
        return Err("Secret должен содержать ровно 32 hex-символа.".to_string());
    }
    let mut out = [0u8; 16];
    let bytes = clean.as_bytes();
    for i in 0..16 {
        let hi = hex_nibble(bytes[i * 2])
            .ok_or_else(|| "Secret содержит недопустимый hex-символ.".to_string())?;
        let lo = hex_nibble(bytes[i * 2 + 1])
            .ok_or_else(|| "Secret содержит недопустимый hex-символ.".to_string())?;
        out[i] = (hi << 4) | lo;
    }
    Ok(out)
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn sha256_prekey_secret(prekey: &[u8], secret: &[u8; 16]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(prekey);
    hasher.update(secret);
    hasher.finalize().into()
}

pub fn parse_client_handshake(
    handshake: &[u8; HANDSHAKE_LEN],
    secret: &[u8; 16],
) -> Option<ParsedHandshake> {
    let mut dec_prekey_iv = [0u8; 48];
    dec_prekey_iv.copy_from_slice(&handshake[SKIP_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN]);

    let dec_key = sha256_prekey_secret(&dec_prekey_iv[..PREKEY_LEN], secret);
    let dec_iv = &dec_prekey_iv[PREKEY_LEN..];

    let mut decrypted = *handshake;
    let mut cipher = Aes256Ctr::new_from_slices(&dec_key, dec_iv).ok()?;
    cipher.apply_keystream(&mut decrypted);

    let mut proto_tag = [0u8; 4];
    proto_tag.copy_from_slice(&decrypted[PROTO_TAG_POS..PROTO_TAG_POS + 4]);
    if proto_tag != PROTO_TAG_ABRIDGED
        && proto_tag != PROTO_TAG_INTERMEDIATE
        && proto_tag != PROTO_TAG_SECURE
    {
        return None;
    }

    let dc_idx = i16::from_le_bytes([decrypted[DC_IDX_POS], decrypted[DC_IDX_POS + 1]]);
    let is_media = dc_idx < 0;
    let raw_dc = dc_idx.unsigned_abs();
    if raw_dc == 0 {
        return None;
    }
    let (dc, is_test_dc) = if raw_dc >= 10000 {
        (raw_dc - 10000, true)
    } else {
        (raw_dc, false)
    };
    if dc == 0 || dc > 500 {
        return None;
    }

    Some(ParsedHandshake {
        dc,
        is_media,
        is_test_dc,
        proto_tag,
        dec_prekey_iv,
    })
}

pub fn generate_relay_init(proto_tag: [u8; 4], dc_idx: i16) -> [u8; HANDSHAKE_LEN] {
    let mut rnd = [0u8; HANDSHAKE_LEN];
    loop {
        OsRng.fill_bytes(&mut rnd);
        if rnd[0] == 0xEF {
            continue;
        }
        let head = [rnd[0], rnd[1], rnd[2], rnd[3]];
        if RESERVED_STARTS.contains(&head) {
            continue;
        }
        if rnd[4..8] == [0, 0, 0, 0] {
            continue;
        }
        break;
    }

    let mut enc_full = rnd;
    let mut cipher = Aes256Ctr::new_from_slices(
        &rnd[SKIP_LEN..SKIP_LEN + PREKEY_LEN],
        &rnd[SKIP_LEN + PREKEY_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN],
    )
    .expect("valid AES-256-CTR key/iv sizes");
    cipher.apply_keystream(&mut enc_full);

    let dc_bytes = dc_idx.to_le_bytes();
    let mut pad = [0u8; 2];
    OsRng.fill_bytes(&mut pad);
    let tail_plain = [
        proto_tag[0],
        proto_tag[1],
        proto_tag[2],
        proto_tag[3],
        dc_bytes[0],
        dc_bytes[1],
        pad[0],
        pad[1],
    ];

    for i in 0..8 {
        let ks = enc_full[PROTO_TAG_POS + i] ^ rnd[PROTO_TAG_POS + i];
        rnd[PROTO_TAG_POS + i] = tail_plain[i] ^ ks;
    }

    rnd
}

pub struct ClientToTgCipher {
    pub clt_dec: Aes256Ctr,
    pub tg_enc: Aes256Ctr,
}

impl ClientToTgCipher {
    pub fn decrypt_client(&mut self, buf: &mut [u8]) {
        self.clt_dec.apply_keystream(buf);
    }

    pub fn encrypt_tg(&mut self, buf: &mut [u8]) {
        self.tg_enc.apply_keystream(buf);
    }
}

pub struct TgToClientCipher {
    pub tg_dec: Aes256Ctr,
    pub clt_enc: Aes256Ctr,
}

impl TgToClientCipher {
    pub fn decrypt_tg(&mut self, buf: &mut [u8]) {
        self.tg_dec.apply_keystream(buf);
    }

    pub fn encrypt_client(&mut self, buf: &mut [u8]) {
        self.clt_enc.apply_keystream(buf);
    }
}

pub struct CryptoCtx {
    pub clt_dec: Aes256Ctr,
    pub clt_enc: Aes256Ctr,
    pub tg_enc: Aes256Ctr,
    pub tg_dec: Aes256Ctr,
}

impl CryptoCtx {
    pub fn new(
        client_dec_prekey_iv: &[u8; 48],
        secret: &[u8; 16],
        relay_init: &[u8; HANDSHAKE_LEN],
    ) -> Self {
        let clt_dec_key = sha256_prekey_secret(&client_dec_prekey_iv[..PREKEY_LEN], secret);
        let clt_dec_iv = &client_dec_prekey_iv[PREKEY_LEN..];

        let mut clt_enc_prekey_iv = *client_dec_prekey_iv;
        clt_enc_prekey_iv.reverse();
        let clt_enc_key = sha256_prekey_secret(&clt_enc_prekey_iv[..PREKEY_LEN], secret);
        let clt_enc_iv = &clt_enc_prekey_iv[PREKEY_LEN..];

        let mut clt_dec = Aes256Ctr::new_from_slices(&clt_dec_key, clt_dec_iv)
            .expect("valid AES-256-CTR key/iv sizes");
        let clt_enc = Aes256Ctr::new_from_slices(&clt_enc_key, clt_enc_iv)
            .expect("valid AES-256-CTR key/iv sizes");

        // Проматываем decryptor клиента мимо 64-байтного init-пакета.
        let mut zero = [0u8; HANDSHAKE_LEN];
        clt_dec.apply_keystream(&mut zero);

        let tg_enc_key = &relay_init[SKIP_LEN..SKIP_LEN + PREKEY_LEN];
        let tg_enc_iv = &relay_init[SKIP_LEN + PREKEY_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN];

        let mut tg_dec_prekey_iv = [0u8; 48];
        tg_dec_prekey_iv.copy_from_slice(&relay_init[SKIP_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN]);
        tg_dec_prekey_iv.reverse();

        let mut tg_enc = Aes256Ctr::new_from_slices(tg_enc_key, tg_enc_iv)
            .expect("valid AES-256-CTR key/iv sizes");
        let tg_dec =
            Aes256Ctr::new_from_slices(&tg_dec_prekey_iv[..PREKEY_LEN], &tg_dec_prekey_iv[PREKEY_LEN..])
                .expect("valid AES-256-CTR key/iv sizes");

        // Проматываем encryptor к Telegram мимо 64-байтного relay init.
        let mut zero_tg = [0u8; HANDSHAKE_LEN];
        tg_enc.apply_keystream(&mut zero_tg);

        Self {
            clt_dec,
            clt_enc,
            tg_enc,
            tg_dec,
        }
    }

    pub fn into_halves(self) -> (ClientToTgCipher, TgToClientCipher) {
        (
            ClientToTgCipher {
                clt_dec: self.clt_dec,
                tg_enc: self.tg_enc,
            },
            TgToClientCipher {
                tg_dec: self.tg_dec,
                clt_enc: self.clt_enc,
            },
        )
    }
}

/// Разделяет TCP-поток от Telegram Desktop на отдельные MTProto-пакеты,
/// чтобы каждый уходил отдельным бинарным фреймом WebSocket.
pub struct MsgSplitter {
    proto_tag: [u8; 4],
    cipher_buf: Vec<u8>,
    plain_buf: Vec<u8>,
    disabled: bool,
}

impl MsgSplitter {
    pub fn new(proto_tag: [u8; 4]) -> Self {
        Self {
            proto_tag,
            cipher_buf: Vec::new(),
            plain_buf: Vec::new(),
            disabled: false,
        }
    }

    pub fn split(&mut self, cipher_chunk: &[u8], plain_chunk: &[u8]) -> Vec<Vec<u8>> {
        if cipher_chunk.is_empty() {
            return Vec::new();
        }
        if self.disabled {
            return vec![cipher_chunk.to_vec()];
        }

        self.cipher_buf.extend_from_slice(cipher_chunk);
        self.plain_buf.extend_from_slice(plain_chunk);

        let mut parts = Vec::new();
        let mut offset = 0usize;
        let total = self.cipher_buf.len();

        while offset < total {
            let Some(packet_len) = self.next_packet_len(offset, total - offset) else {
                break;
            };
            if packet_len == 0 {
                parts.push(self.cipher_buf[offset..].to_vec());
                offset = total;
                self.disabled = true;
                break;
            }
            parts.push(self.cipher_buf[offset..offset + packet_len].to_vec());
            offset += packet_len;
        }

        if offset > 0 {
            self.cipher_buf.drain(..offset);
            self.plain_buf.drain(..offset);
        }

        parts
    }

    pub fn flush(&mut self) -> Option<Vec<u8>> {
        if self.cipher_buf.is_empty() {
            return None;
        }
        self.plain_buf.clear();
        Some(std::mem::take(&mut self.cipher_buf))
    }

    fn next_packet_len(&self, offset: usize, avail: usize) -> Option<usize> {
        if avail == 0 {
            return None;
        }
        if self.proto_tag == PROTO_TAG_ABRIDGED {
            let first = self.plain_buf[offset];
            let (header_len, payload_len): (usize, usize) = if first == 0x7F || first == 0xFF {
                if avail < 4 {
                    return None;
                }
                let words = u32::from_le_bytes([
                    self.plain_buf[offset + 1],
                    self.plain_buf[offset + 2],
                    self.plain_buf[offset + 3],
                    0,
                ]) as usize;
                (4, words * 4)
            } else {
                (1, ((first & 0x7F) as usize) * 4)
            };
            if payload_len == 0 || payload_len > MAX_SPLITTER_PACKET {
                return Some(0);
            }
            let packet_len = header_len.saturating_add(payload_len);
            if avail < packet_len {
                None
            } else {
                Some(packet_len)
            }
        } else if self.proto_tag == PROTO_TAG_INTERMEDIATE || self.proto_tag == PROTO_TAG_SECURE {
            if avail < 4 {
                return None;
            }
            let raw_len = u32::from_le_bytes([
                self.plain_buf[offset],
                self.plain_buf[offset + 1],
                self.plain_buf[offset + 2],
                self.plain_buf[offset + 3],
            ]);
            let payload_len = (raw_len & 0x7FFF_FFFF) as usize;
            if payload_len == 0 || payload_len > MAX_SPLITTER_PACKET {
                return Some(0);
            }
            let packet_len = 4usize.saturating_add(payload_len);
            if avail < packet_len {
                None
            } else {
                Some(packet_len)
            }
        } else {
            Some(0)
        }
    }
}

/// Убирает padding из расшифрованного тела MTProto-пакета для отправки через CF HTTP/2 `/api`.
pub fn strip_secure_padding(body: Vec<u8>, proto_tag: [u8; 4]) -> Result<Vec<u8>, String> {
    let len = body.len();
    let max_with_pad = if proto_tag == PROTO_TAG_SECURE {
        MAX_H2_PACKET + MAX_PLAIN_PADDING
    } else {
        MAX_H2_PACKET
    };
    if len < 24 || len > max_with_pad {
        return Err(format!("Недопустимый размер MTProto-пакета: {len}"));
    }

    let trimmed = if proto_tag == PROTO_TAG_SECURE {
        let (packet_len, max_pad) = if body[..8] == [0u8; 8] {
            let inner = u32::from_le_bytes([body[16], body[17], body[18], body[19]]) as usize;
            (20 + inner, MAX_PLAIN_PADDING)
        } else {
            (24 + ((len - 24) / 16) * 16, 15)
        };
        if packet_len < 24 || packet_len > len || len - packet_len > max_pad {
            return Err(format!(
                "Некорректный padding MTProto-пакета: frame={len}, packet={packet_len}"
            ));
        }
        body[..packet_len].to_vec()
    } else {
        body
    };

    if trimmed.len() % 4 != 0 || trimmed.len() > MAX_H2_PACKET {
        return Err("Невыровненный размер MTProto-пакета".to_string());
    }
    Ok(trimmed)
}

/// Кодирует ответ от CF HTTP/2 `/api` обратно в формат локального MTProto-транспорта клиента.
pub fn encode_mtproto_reply(body: &[u8], proto_tag: [u8; 4]) -> Result<Vec<u8>, String> {
    if body.is_empty() || body.len() % 4 != 0 || body.len() > MAX_H2_PACKET {
        return Err(format!(
            "Некорректная длина ответа HTTP MTProto: {}",
            body.len()
        ));
    }
    if proto_tag == PROTO_TAG_ABRIDGED {
        let words = body.len() / 4;
        let mut out = Vec::with_capacity(4 + body.len());
        if words < 0x7F {
            out.push(words as u8);
        } else {
            let wb = (words as u32).to_le_bytes();
            out.push(0x7F);
            out.extend_from_slice(&wb[..3]);
        }
        out.extend_from_slice(body);
        Ok(out)
    } else {
        let pad_len = if proto_tag == PROTO_TAG_SECURE {
            let mut b = [0u8; 1];
            OsRng.fill_bytes(&mut b);
            (b[0] % 4) as usize
        } else {
            0
        };
        let total = (body.len() + pad_len) as u32;
        let mut out = Vec::with_capacity(4 + body.len() + pad_len);
        out.extend_from_slice(&total.to_le_bytes());
        out.extend_from_slice(body);
        if pad_len > 0 {
            let mut pad = vec![0u8; pad_len];
            OsRng.fill_bytes(&mut pad);
            out.extend_from_slice(&pad);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_client_init(secret: &[u8; 16], proto_tag: [u8; 4], dc_idx: i16) -> [u8; HANDSHAKE_LEN] {
        let mut init = [0u8; HANDSHAKE_LEN];
        OsRng.fill_bytes(&mut init);
        init[0] = 0x11;
        let key = sha256_prekey_secret(&init[SKIP_LEN..SKIP_LEN + PREKEY_LEN], secret);
        let iv = &init[SKIP_LEN + PREKEY_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN];
        let mut enc_full = init;
        let mut c = Aes256Ctr::new_from_slices(&key, iv).unwrap();
        c.apply_keystream(&mut enc_full);
        let dc_bytes = dc_idx.to_le_bytes();
        let tail = [
            proto_tag[0],
            proto_tag[1],
            proto_tag[2],
            proto_tag[3],
            dc_bytes[0],
            dc_bytes[1],
            0xAB,
            0xCD,
        ];
        for i in 0..8 {
            let ks = enc_full[PROTO_TAG_POS + i] ^ init[PROTO_TAG_POS + i];
            init[PROTO_TAG_POS + i] = tail[i] ^ ks;
        }
        init
    }

    #[test]
    fn handshake_and_crypto_ctx_roundtrip() {
        let secret = decode_secret_hex("dd0102030405060708090a0b0c0d0e0f10").unwrap();
        for (tag, dc_idx, exp_dc, exp_media, exp_test) in [
            (PROTO_TAG_ABRIDGED, 2i16, 2u16, false, false),
            (PROTO_TAG_INTERMEDIATE, -4i16, 4u16, true, false),
            (PROTO_TAG_SECURE, -10002i16, 2u16, true, true),
        ] {
            let init = build_client_init(&secret, tag, dc_idx);
            let parsed = parse_client_handshake(&init, &secret).expect("handshake must parse");
            assert_eq!(parsed.dc, exp_dc);
            assert_eq!(parsed.is_media, exp_media);
            assert_eq!(parsed.is_test_dc, exp_test);
            assert_eq!(parsed.dc_idx(), dc_idx);
            assert_eq!(parsed.proto_tag, tag);

            let relay = generate_relay_init(parsed.proto_tag, parsed.dc_idx());
            assert_ne!(relay[0], 0xEF);
            assert_ne!(&relay[4..8], &[0, 0, 0, 0]);

            // Проверяем обратную совместимость CryptoCtx с клиентом и Telegram-стороной
            let ctx = CryptoCtx::new(&parsed.dec_prekey_iv, &secret, &relay);
            let (mut up, mut down) = ctx.into_halves();

            let clt_enc_key = sha256_prekey_secret(&init[SKIP_LEN..SKIP_LEN + PREKEY_LEN], &secret);
            let clt_enc_iv = &init[SKIP_LEN + PREKEY_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN];
            let mut client_tx = Aes256Ctr::new_from_slices(&clt_enc_key, clt_enc_iv).unwrap();
            let mut dummy = [0u8; HANDSHAKE_LEN];
            client_tx.apply_keystream(&mut dummy);

            let mut msg = b"hello mtproto bridge".to_vec();
            client_tx.apply_keystream(&mut msg);
            up.decrypt_client(&mut msg);
            assert_eq!(&msg, b"hello mtproto bridge");
            up.encrypt_tg(&mut msg);

            let mut tg_rx = Aes256Ctr::new_from_slices(
                &relay[SKIP_LEN..SKIP_LEN + PREKEY_LEN],
                &relay[SKIP_LEN + PREKEY_LEN..SKIP_LEN + PREKEY_LEN + IV_LEN],
            )
            .unwrap();
            let mut dummy2 = [0u8; HANDSHAKE_LEN];
            tg_rx.apply_keystream(&mut dummy2);
            tg_rx.apply_keystream(&mut msg);
            assert_eq!(&msg, b"hello mtproto bridge");

            // Обратное направление (TG -> client)
            let mut rev_relay = [0u8; 48];
            rev_relay.copy_from_slice(&relay[SKIP_LEN..SKIP_LEN + 48]);
            rev_relay.reverse();
            let mut tg_tx =
                Aes256Ctr::new_from_slices(&rev_relay[..32], &rev_relay[32..]).unwrap();
            let mut reply = b"response from telegram dc".to_vec();
            tg_tx.apply_keystream(&mut reply);
            down.decrypt_tg(&mut reply);
            assert_eq!(&reply, b"response from telegram dc");
            down.encrypt_client(&mut reply);

            let mut rev_clt = parsed.dec_prekey_iv;
            rev_clt.reverse();
            let clt_dec_key = sha256_prekey_secret(&rev_clt[..32], &secret);
            let mut client_rx =
                Aes256Ctr::new_from_slices(&clt_dec_key, &rev_clt[32..]).unwrap();
            client_rx.apply_keystream(&mut reply);
            assert_eq!(&reply, b"response from telegram dc");
        }
    }

    #[test]
    fn msg_splitter_splits_abridged_and_intermediate_packets() {
        // Abridged: пакет 1 (len=1 + 4 bytes) + пакет 2 (разделённый на 2 куска)
        let mut s = MsgSplitter::new(PROTO_TAG_ABRIDGED);
        let p1 = vec![0x01u8, 1, 2, 3, 4];
        let p2 = vec![0x02u8, 10, 11, 12, 13, 14, 15, 16, 17];
        let mut first_chunk = p1.clone();
        first_chunk.extend_from_slice(&p2[..4]);
        let out1 = s.split(&first_chunk, &first_chunk);
        assert_eq!(out1, vec![p1]);
        let out2 = s.split(&p2[4..], &p2[4..]);
        assert_eq!(out2, vec![p2]);
        assert!(s.flush().is_none());

        // Intermediate: два склеенных пакета в одном куске
        let mut s2 = MsgSplitter::new(PROTO_TAG_INTERMEDIATE);
        let mut m1 = 8u32.to_le_bytes().to_vec();
        m1.extend_from_slice(&[1; 8]);
        let mut m2 = 4u32.to_le_bytes().to_vec();
        m2.extend_from_slice(&[9; 4]);
        let mut combined = m1.clone();
        combined.extend_from_slice(&m2);
        assert_eq!(s2.split(&combined, &combined), vec![m1, m2]);
    }

    #[test]
    fn h2_reply_encoding_abridged_and_secure() {
        let body = vec![0x42u8; 28];
        let abr = encode_mtproto_reply(&body, PROTO_TAG_ABRIDGED).unwrap();
        assert_eq!(abr[0], 7);
        assert_eq!(&abr[1..], body.as_slice());

        let sec = encode_mtproto_reply(&body, PROTO_TAG_SECURE).unwrap();
        let len = u32::from_le_bytes([sec[0], sec[1], sec[2], sec[3]]) as usize;
        assert_eq!(sec.len(), 4 + len);
        assert!(len >= 28 && len <= 31);

        let mut padded_pkt = vec![0u8; 32];
        padded_pkt[..8].copy_from_slice(&[0u8; 8]);
        padded_pkt[16..20].copy_from_slice(&8u32.to_le_bytes());
        let stripped = strip_secure_padding(padded_pkt, PROTO_TAG_SECURE).unwrap();
        assert_eq!(stripped.len(), 28);
    }

    #[test]
    fn normalizes_dd_prefixed_and_uppercase_secret() {
        let expected = "0102030405060708090a0b0c0d0e0f10";
        assert_eq!(
            normalize_secret_hex("dd0102030405060708090a0b0c0d0e0f10").unwrap(),
            expected
        );
        assert_eq!(
            normalize_secret_hex("  DD0102030405060708090A0B0C0D0E0F10  ").unwrap(),
            expected
        );
        assert_eq!(
            normalize_secret_hex("0102030405060708090A0B0C0D0E0F10").unwrap(),
            expected
        );
        assert!(normalize_secret_hex("short").is_err());
        assert!(normalize_secret_hex("zz02030405060708090a0b0c0d0e0f10").is_err());
    }

    #[test]
    fn msg_splitter_disables_on_oversized_packet_instead_of_stalling() {
        let mut s = MsgSplitter::new(PROTO_TAG_INTERMEDIATE);
        let mut oversized = 50_000_000u32.to_le_bytes().to_vec();
        oversized.extend_from_slice(&[1, 2, 3, 4]);
        let parts = s.split(&oversized, &oversized);
        assert_eq!(parts, vec![oversized]);
        assert!(s.flush().is_none());
        let tail = vec![9, 8, 7];
        assert_eq!(s.split(&tail, &tail), vec![tail]);
    }
}
