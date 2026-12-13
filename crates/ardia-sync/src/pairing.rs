use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use ardia_state::sync_engine::sync_core::SyncKeys;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use sha2::Sha256;
use zeroize::Zeroizing;

const FIELD_MOD_P_2: u64 = (1u64 << 51) - 1;
const X25519_BASEPOINT: [u8; 32] = {
    let mut u = [0u8; 32];
    u[0] = 9;
    u
};

#[derive(Clone, Copy)]
struct Fe([u64; 5]);

impl Fe {
    const ZERO: Fe = Fe([0; 5]);
    const ONE: Fe = Fe([1, 0, 0, 0, 0]);

    fn from_bytes(bytes: &[u8; 32]) -> Fe {
        let load8 = |offset: usize| -> u64 {
            u64::from_le_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
                bytes[offset + 4],
                bytes[offset + 5],
                bytes[offset + 6],
                bytes[offset + 7],
            ])
        };
        let t0 = load8(0) & FIELD_MOD_P_2;
        let t1 = (load8(6) >> 3) & FIELD_MOD_P_2;
        let t2 = (load8(12) >> 6) & FIELD_MOD_P_2;
        let t3 = (load8(19) >> 1) & FIELD_MOD_P_2;
        let t4 = (load8(24) >> 12) & FIELD_MOD_P_2;
        Fe([t0, t1, t2, t3, t4])
    }

    fn reduce(mut l: [u64; 5]) -> Fe {
        for _ in 0..2 {
            let c0 = l[0] >> 51;
            l[1] += c0;
            l[0] &= FIELD_MOD_P_2;
            let c1 = l[1] >> 51;
            l[2] += c1;
            l[1] &= FIELD_MOD_P_2;
            let c2 = l[2] >> 51;
            l[3] += c2;
            l[2] &= FIELD_MOD_P_2;
            let c3 = l[3] >> 51;
            l[4] += c3;
            l[3] &= FIELD_MOD_P_2;
            let c4 = l[4] >> 51;
            l[0] += c4 * 19;
            l[4] &= FIELD_MOD_P_2;
        }
        Fe(l)
    }

    fn to_bytes(self) -> [u8; 32] {
        let Fe(mut h) = Self::reduce(self.0);
        let mut q = (h[0] + 19) >> 51;
        q = (h[1] + q) >> 51;
        q = (h[2] + q) >> 51;
        q = (h[3] + q) >> 51;
        q = (h[4] + q) >> 51;
        h[0] += 19 * q;
        let c0 = h[0] >> 51;
        h[0] &= FIELD_MOD_P_2;
        h[1] += c0;
        let c1 = h[1] >> 51;
        h[1] &= FIELD_MOD_P_2;
        h[2] += c1;
        let c2 = h[2] >> 51;
        h[2] &= FIELD_MOD_P_2;
        h[3] += c2;
        let c3 = h[3] >> 51;
        h[3] &= FIELD_MOD_P_2;
        h[4] += c3;
        h[4] &= FIELD_MOD_P_2;

        let mut out = [0u8; 32];
        let mut bits = 0u128;
        let mut nbits = 0u32;
        let mut idx = 0usize;
        for limb in h {
            bits |= (limb as u128) << nbits;
            nbits += 51;
            while nbits >= 8 && idx < 32 {
                out[idx] = (bits & 0xff) as u8;
                bits >>= 8;
                nbits -= 8;
                idx += 1;
            }
        }
        if idx < 32 {
            out[idx] = (bits & 0xff) as u8;
        }
        out
    }

    fn add(self, rhs: Fe) -> Fe {
        Fe([
            self.0[0] + rhs.0[0],
            self.0[1] + rhs.0[1],
            self.0[2] + rhs.0[2],
            self.0[3] + rhs.0[3],
            self.0[4] + rhs.0[4],
        ])
    }

    fn sub(self, rhs: Fe) -> Fe {
        let two_p0: u64 = (1u64 << 52) - 38;
        let two_p: u64 = (1u64 << 52) - 2;
        Self::reduce([
            self.0[0] + two_p0 - rhs.0[0],
            self.0[1] + two_p - rhs.0[1],
            self.0[2] + two_p - rhs.0[2],
            self.0[3] + two_p - rhs.0[3],
            self.0[4] + two_p - rhs.0[4],
        ])
    }

    fn mul(self, rhs: Fe) -> Fe {
        let a = self.0;
        let b = rhs.0;
        let a0 = a[0] as u128;
        let a1 = a[1] as u128;
        let a2 = a[2] as u128;
        let a3 = a[3] as u128;
        let a4 = a[4] as u128;
        let b0 = b[0] as u128;
        let b1 = b[1] as u128;
        let b2 = b[2] as u128;
        let b3 = b[3] as u128;
        let b4 = b[4] as u128;

        let b1_19 = b1 * 19;
        let b2_19 = b2 * 19;
        let b3_19 = b3 * 19;
        let b4_19 = b4 * 19;

        let mut t0 = a0 * b0 + a1 * b4_19 + a2 * b3_19 + a3 * b2_19 + a4 * b1_19;
        let mut t1 = a0 * b1 + a1 * b0 + a2 * b4_19 + a3 * b3_19 + a4 * b2_19;
        let mut t2 = a0 * b2 + a1 * b1 + a2 * b0 + a3 * b4_19 + a4 * b3_19;
        let mut t3 = a0 * b3 + a1 * b2 + a2 * b1 + a3 * b0 + a4 * b4_19;
        let mut t4 = a0 * b4 + a1 * b3 + a2 * b2 + a3 * b1 + a4 * b0;

        let mask = FIELD_MOD_P_2 as u128;
        t1 += t0 >> 51;
        t0 &= mask;
        t2 += t1 >> 51;
        t1 &= mask;
        t3 += t2 >> 51;
        t2 &= mask;
        t4 += t3 >> 51;
        t3 &= mask;
        t0 += (t4 >> 51) * 19;
        t4 &= mask;
        t1 += t0 >> 51;
        t0 &= mask;
        Fe([t0 as u64, t1 as u64, t2 as u64, t3 as u64, t4 as u64])
    }

    fn sq(self) -> Fe {
        self.mul(self)
    }

    fn mul_a24(self) -> Fe {
        let a24 = 121_665u128;
        let mask = FIELD_MOD_P_2 as u128;
        let mut t0 = (self.0[0] as u128) * a24;
        let mut t1 = (self.0[1] as u128) * a24;
        let mut t2 = (self.0[2] as u128) * a24;
        let mut t3 = (self.0[3] as u128) * a24;
        let mut t4 = (self.0[4] as u128) * a24;
        t1 += t0 >> 51;
        t0 &= mask;
        t2 += t1 >> 51;
        t1 &= mask;
        t3 += t2 >> 51;
        t2 &= mask;
        t4 += t3 >> 51;
        t3 &= mask;
        t0 += (t4 >> 51) * 19;
        t4 &= mask;
        t1 += t0 >> 51;
        t0 &= mask;
        Fe([t0 as u64, t1 as u64, t2 as u64, t3 as u64, t4 as u64])
    }

    fn invert(self) -> Fe {
        let z2 = self.sq();
        let z9 = z2.sq().sq().mul(self);
        let z11 = z9.mul(z2);
        let t0 = z11.sq().mul(z9);
        let mut t1 = t0;
        for _ in 0..5 {
            t1 = t1.sq();
        }
        let z2_10_0 = t1.mul(t0);
        let mut t2 = z2_10_0;
        for _ in 0..10 {
            t2 = t2.sq();
        }
        let z2_20_0 = t2.mul(z2_10_0);
        let mut t3 = z2_20_0;
        for _ in 0..20 {
            t3 = t3.sq();
        }
        let z2_40_0 = t3.mul(z2_20_0);
        let mut t4 = z2_40_0;
        for _ in 0..10 {
            t4 = t4.sq();
        }
        let z2_50_0 = t4.mul(z2_10_0);
        let mut t5 = z2_50_0;
        for _ in 0..50 {
            t5 = t5.sq();
        }
        let z2_100_0 = t5.mul(z2_50_0);
        let mut t6 = z2_100_0;
        for _ in 0..100 {
            t6 = t6.sq();
        }
        let z2_200_0 = t6.mul(z2_100_0);
        let mut t7 = z2_200_0;
        for _ in 0..50 {
            t7 = t7.sq();
        }
        let z2_250_0 = t7.mul(z2_50_0);
        let mut out = z2_250_0;
        for _ in 0..5 {
            out = out.sq();
        }
        out.mul(z11)
    }

    fn cswap(swap: u64, a: &mut Fe, b: &mut Fe) {
        let mask = 0u64.wrapping_sub(swap & 1);
        for i in 0..5 {
            let x = mask & (a.0[i] ^ b.0[i]);
            a.0[i] ^= x;
            b.0[i] ^= x;
        }
    }
}

pub fn x25519(scalar: &[u8; 32], u_coord: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    let mut k = Zeroizing::new(*scalar);
    k[0] &= 248;
    k[31] &= 127;
    k[31] |= 64;

    let mut u = *u_coord;
    u[31] &= 127;

    let x_1 = Fe::from_bytes(&u);
    let mut x_2 = Fe::ONE;
    let mut z_2 = Fe::ZERO;
    let mut x_3 = x_1;
    let mut z_3 = Fe::ONE;
    let mut swap = 0u64;

    for t in (0..255).rev() {
        let k_t = u64::from((k[t >> 3] >> (t & 7)) & 1);
        swap ^= k_t;
        Fe::cswap(swap, &mut x_2, &mut x_3);
        Fe::cswap(swap, &mut z_2, &mut z_3);
        swap = k_t;

        let a = x_2.add(z_2);
        let aa = a.sq();
        let b = x_2.sub(z_2);
        let bb = b.sq();
        let e = aa.sub(bb);
        let c = x_3.add(z_3);
        let d = x_3.sub(z_3);
        let da = d.mul(a);
        let cb = c.mul(b);
        x_3 = da.add(cb).sq();
        z_3 = x_1.mul(da.sub(cb).sq());
        x_2 = aa.mul(bb);
        z_2 = e.mul(aa.add(e.mul_a24()));
    }
    Fe::cswap(swap, &mut x_2, &mut x_3);
    Fe::cswap(swap, &mut z_2, &mut z_3);
    Zeroizing::new(x_2.mul(z_2.invert()).to_bytes())
}

pub fn x25519_public(scalar: &[u8; 32]) -> [u8; 32] {
    *x25519(scalar, &X25519_BASEPOINT)
}

pub struct PairingKeypair {
    pub secret: Zeroizing<[u8; 32]>,
    pub public: [u8; 32],
}

pub fn generate_keypair() -> Result<PairingKeypair, String> {
    use ardia_crypto::Crypto as _;
    let mut secret = Zeroizing::new([0u8; 32]);
    ardia_crypto::Backend::fill_random(&mut *secret)
        .map_err(|_| "could not generate pairing key".to_owned())?;
    let public = x25519_public(&secret);
    Ok(PairingKeypair { secret, public })
}

fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn derive_pairing_key(
    shared: &[u8; 32],
    code: &str,
    slot_id: &str,
    opener_pub: &[u8; 32],
    joiner_pub: &[u8; 32],
) -> Zeroizing<[u8; 32]> {
    let norm = normalize_code(code);
    let mut salt = Vec::with_capacity(norm.len() + slot_id.len() + 64);
    salt.extend_from_slice(norm.as_bytes());
    salt.extend_from_slice(slot_id.as_bytes());
    salt.extend_from_slice(opener_pub);
    salt.extend_from_slice(joiner_pub);
    let hk = Hkdf::<Sha256>::new(Some(&salt), shared);
    let mut out = Zeroizing::new([0u8; 32]);
    let _ = hk.expand(b"ardia-sync-pair-cdk/v2", &mut *out);
    out
}

pub fn encode_pub(pk: &[u8; 32]) -> String {
    URL_SAFE_NO_PAD.encode(pk)
}

pub fn decode_pub(encoded: &str) -> Option<[u8; 32]> {
    URL_SAFE_NO_PAD.decode(encoded).ok()?.try_into().ok()
}

pub fn seal_sync_root_for_joiner(
    sync_root: &[u8; 32],
    opener: &PairingKeypair,
    joiner_pub: &[u8; 32],
    code: &str,
    slot_id: &str,
    chain_tag: &str,
    new_device_id: &str,
) -> Option<String> {
    use ardia_crypto::Crypto as _;
    let shared = x25519(&opener.secret, joiner_pub);
    if shared.iter().all(|&b| b == 0) {
        return None;
    }
    let key = derive_pairing_key(&shared, code, slot_id, &opener.public, joiner_pub);
    let cipher = Aes256Gcm::new_from_slice(&*key).ok()?;
    let mut nonce_bytes = [0u8; 12];
    ardia_crypto::Backend::fill_random(&mut nonce_bytes).ok()?;
    let aad = format!("{slot_id}:{chain_tag}");
    let mut plain = Zeroizing::new(Vec::with_capacity(32 + new_device_id.len()));
    plain.extend_from_slice(sync_root);
    plain.extend_from_slice(new_device_id.as_bytes());
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce_bytes),
            Payload {
                msg: &plain,
                aad: aad.as_bytes(),
            },
        )
        .ok()?;
    let mut out = Vec::with_capacity(12 + ct.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ct);
    Some(URL_SAFE_NO_PAD.encode(out))
}

pub fn open_sync_root_from_opener(
    bundle_b64: &str,
    joiner: &PairingKeypair,
    opener_pub: &[u8; 32],
    code: &str,
    slot_id: &str,
    chain_tag: &str,
) -> Option<(Zeroizing<[u8; 32]>, String)> {
    let raw = URL_SAFE_NO_PAD.decode(bundle_b64).ok()?;
    if raw.len() < 12 + 32 + 16 {
        return None;
    }
    let shared = x25519(&joiner.secret, opener_pub);
    if shared.iter().all(|&b| b == 0) {
        return None;
    }
    let key = derive_pairing_key(&shared, code, slot_id, opener_pub, &joiner.public);
    let cipher = Aes256Gcm::new_from_slice(&*key).ok()?;
    let aad = format!("{slot_id}:{chain_tag}");
    let plain = Zeroizing::new(
        cipher
            .decrypt(
                Nonce::from_slice(&raw[..12]),
                Payload {
                    msg: &raw[12..],
                    aad: aad.as_bytes(),
                },
            )
            .ok()?,
    );
    if plain.len() <= 32 {
        return None;
    }
    let mut sync_root = Zeroizing::new([0u8; 32]);
    sync_root.copy_from_slice(&plain[..32]);
    let device_id = String::from_utf8(plain[32..].to_vec()).ok()?;
    if device_id.is_empty() || SyncKeys::from_relay_sync_root(&sync_root).chain_tag() != chain_tag {
        return None;
    }
    Some((sync_root, device_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> [u8; 32] {
        let mut out = [0u8; 32];
        for i in 0..32 {
            out[i] = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap();
        }
        out
    }

    #[test]
    fn x25519_matches_rfc7748_section_6_1_vectors() {
        let s1 = hex("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4");
        let u1 = hex("e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c");
        let e1 = hex("c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552");
        assert_eq!(*x25519(&s1, &u1), e1);

        let alice_sk = hex("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a");
        let alice_pk = hex("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
        let bob_sk = hex("5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb");
        let bob_pk = hex("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f");
        let shared = hex("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
        assert_eq!(x25519_public(&alice_sk), alice_pk);
        assert_eq!(x25519_public(&bob_sk), bob_pk);
        assert_eq!(*x25519(&alice_sk, &bob_pk), shared);
        assert_eq!(*x25519(&bob_sk, &alice_pk), shared);
    }

    #[test]
    fn sync_root_pairing_round_trips_and_rejects_wrong_code_or_chain() {
        let opener = generate_keypair().unwrap();
        let joiner = generate_keypair().unwrap();
        let root = SyncKeys::derive_relay_sync_root(&[42u8; 32]);
        let chain = SyncKeys::from_relay_sync_root(&root).chain_tag().to_owned();
        let seal = |root: &[u8; 32], chain: &str| {
            seal_sync_root_for_joiner(
                root,
                &opener,
                &joiner.public,
                "AB34CD",
                "slot-1",
                chain,
                "dev-b",
            )
            .unwrap()
        };
        let open = |bundle: &str, code: &str, chain: &str| {
            open_sync_root_from_opener(bundle, &joiner, &opener.public, code, "slot-1", chain)
        };
        let bundle = seal(&root, chain.as_str());
        let (opened_root, opened_dev) = open(bundle.as_str(), "ab34cd", chain.as_str()).unwrap();
        assert_eq!(*opened_root, *root);
        assert_eq!(opened_dev, "dev-b");
        assert!(open(bundle.as_str(), "WRONG1", chain.as_str()).is_none());
        let other = SyncKeys::new(&[42u8; 32]).chain_tag().to_owned();
        assert!(
            open(
                seal(&root, other.as_str()).as_str(),
                "AB34CD",
                other.as_str()
            )
            .is_none()
        );
        assert!(
            open(
                seal(&[42u8; 32], chain.as_str()).as_str(),
                "AB34CD",
                chain.as_str()
            )
            .is_none()
        );
    }

    #[test]
    fn pairing_keys_use_the_v2_label() {
        let shared = [7u8; 32];
        let derived = derive_pairing_key(&shared, "ab-34", "slot", &[1u8; 32], &[2u8; 32]);
        let mut salt = b"AB34slot".to_vec();
        salt.extend_from_slice(&[1u8; 32]);
        salt.extend_from_slice(&[2u8; 32]);
        let mut expected = [0u8; 32];
        Hkdf::<Sha256>::new(Some(&salt), &shared)
            .expand(b"ardia-sync-pair-cdk/v2", &mut expected)
            .unwrap();
        assert_eq!(*derived, expected);
    }
}
