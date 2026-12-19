//! Encryption of written objects with the standard security handler: AES-256 (revision 6) only.
//! RC4 and AES-128 files are read and decrypted, never written. Strings and streams are encrypted
//! one object at a time as they are written.

use super::obj::{Dict, Obj};
use aes::cipher::{Array, BlockCipherEncrypt, KeyInit};
use reader_core::{Error, ErrorKind, Result};
use sha2::{Digest, Sha256, Sha384, Sha512};
use zeroize::{Zeroize, Zeroizing};

/// The passwords are wiped from memory when these are dropped (as are the keys made from them).
#[derive(Clone, Debug)]
pub struct EncryptOptions {
    pub user_password: String,
    pub owner_password: String,
    pub print: bool,
    pub print_high_quality: bool,
    pub modify: bool,
    pub copy: bool,
    pub annotate: bool,
    pub fill_forms: bool,
    pub accessibility: bool,
    pub assemble: bool,
    pub encrypt_metadata: bool,
}

impl Drop for EncryptOptions {
    fn drop(&mut self) {
        self.user_password.zeroize();
        self.owner_password.zeroize();
    }
}

/// How a save keeps `src` encrypted as it was (none when it isn't): AES-256 with the same user
/// password (the one it was opened with, or none when it opens without one) and the same
/// permissions; the owner password when it was opened with that, else a random one nobody knows,
/// so the restrictions can't be lifted either. Patched: an error when there are no random numbers
/// for that one, which fails the save; it was none, and the document was saved decrypted.
pub fn kept(src: &super::Source) -> Result<Option<EncryptOptions>> {
    if !src.trailer.encrypted {
        return Ok(None);
    }
    // A rewrite makes one encryption for the whole file: a document whose embedded files have a
    // crypt filter of their own (/EFF, or a /CF filter that opens only /EFOpen) would come back
    // with them under the document's filter, a silent downgrade. Refused, not written.
    if let Some(what) = attachment_only(src) {
        return Err(Error::new(
            ErrorKind::Unsupported,
            format!("the document's embedded files use their own encryption ({what}): rewriting it would replace that with the document's, so nothing was written"),
        ));
    }
    let pw = src.password().unwrap_or("").to_string();
    let open = src.opens_without_password();
    let user = if open { String::new() } else { pw.clone() };
    let owner = if !pw.is_empty() && src.opened_with_owner_password() {
        pw
    } else {
        let mut b = [0u8; 16];
        random(&mut b)?;
        b.iter().map(|x| format!("{x:02x}")).collect()
    };
    // Unknown permissions: as the app's own encryption does, everything allowed.
    let p = src.trailer.permissions.unwrap_or(-1) as u32;
    let on = |bit: u32| p & (1 << bit) != 0;
    Ok(Some(EncryptOptions {
        user_password: user,
        owner_password: owner,
        print: on(2),
        modify: on(3),
        copy: on(4),
        annotate: on(5),
        fill_forms: on(8),
        accessibility: on(9),
        assemble: on(10),
        print_high_quality: on(11),
        encrypt_metadata: true,
    }))
}

/// The standard security handler's attachment-only encryption, if it has one: `/EFF` set to a
/// filter other than `Identity` (the embedded files' crypt filter), or a `/CF` filter with
/// `/AuthEvent /EFOpen` (it exists only to decrypt an embedded file when one is opened).
/// A rewrite has one crypt filter for every stream, so it cannot reproduce this.
fn attachment_only(src: &super::Source) -> Option<String> {
    use hayro_interpret::hayro_syntax::object::{Dict as HDict, Name};
    let id = crate::inspect::find_encrypt_ref(src.data())?;
    let d = src.pdf.xref().get::<HDict<'_>>(id)?;
    if let Some(eff) = d.get::<Name<'_>>(b"EFF")
        && eff.as_str() != "Identity"
    {
        return Some(format!("/EFF /{}", eff.as_str()));
    }
    let cf = d.get::<HDict<'_>>(b"CF")?;
    for (name, v) in cf.entries() {
        let Some(filter) = (match v {
            hayro_interpret::hayro_syntax::object::MaybeRef::Ref(r) => src.pdf.xref().get::<HDict<'_>>(r.into()),
            hayro_interpret::hayro_syntax::object::MaybeRef::NotRef(hayro_interpret::hayro_syntax::object::Object::Dict(x)) => Some(x),
            _ => None,
        }) else { continue };
        if filter.get::<Name<'_>>(b"AuthEvent").is_some_and(|n| n.as_str() == "EFOpen") {
            return Some(format!("/CF /{} /AuthEvent /EFOpen", name.as_str()));
        }
    }
    None
}

pub fn random(buf: &mut [u8]) -> Result<()> {
    #[cfg(test)]
    if tests::FAIL_RANDOM.with(|f| f.get()) {
        return Err(Error::new(ErrorKind::Io, "no random numbers for the key: failing for a test"));
    }
    getrandom::fill(buf).map_err(|e| Error::new(ErrorKind::Io, format!("no random numbers for the key: {e}")))
}

/// AES-CBC over whole blocks (no padding) with the given 16- or 32-byte key.
fn cbc(key: &[u8], iv: &[u8; 16], data: &mut [u8]) {
    let mut prev = *iv;
    let mut run = |enc: &dyn Fn(&mut [u8; 16])| {
        for chunk in data.as_chunks_mut::<16>().0 {
            let mut b: [u8; 16] = *chunk;
            for k in 0..16 {
                b[k] ^= prev[k];
            }
            enc(&mut b);
            chunk.copy_from_slice(&b);
            prev = b;
        }
    };
    if key.len() == 32 {
        let c = aes::Aes256::new(&Array::from(<[u8; 32]>::try_from(key).unwrap()));
        run(&|b| {
            let mut a = Array::from(*b);
            c.encrypt_block(&mut a);
            b.copy_from_slice(&a);
        });
    } else {
        let c = aes::Aes128::new(&Array::from(<[u8; 16]>::try_from(&key[..16]).unwrap()));
        run(&|b| {
            let mut a = Array::from(*b);
            c.encrypt_block(&mut a);
            b.copy_from_slice(&a);
        });
    }
}

/// AES-256 in counter mode from `iv` (a 128-bit big-endian counter): encrypting and decrypting are
/// the same.
pub(crate) fn ctr(key: &[u8; 32], iv: [u8; 16], data: &mut [u8]) {
    let c = aes::Aes256::new(&Array::from(*key));
    let mut n = u128::from_be_bytes(iv);
    for chunk in data.chunks_mut(16) {
        let mut b = Array::from(n.to_be_bytes());
        c.encrypt_block(&mut b);
        for (x, k) in chunk.iter_mut().zip(b.iter()) {
            *x ^= k;
        }
        n = n.wrapping_add(1);
    }
}

/// HMAC-SHA-256 (RFC 2104) of `parts` one after another. Ours, as CBC above is: the tree has AES and
/// SHA-2 and no MAC crate.
pub(crate) fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut k = Zeroizing::new([0u8; 64]);
    if key.len() > 64 {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let padded = |b: u8| {
        let mut h = Sha256::new();
        h.update(Zeroizing::new(k.map(|x| x ^ b)).as_slice());
        h
    };
    let mut inner = padded(0x36);
    for p in parts {
        inner.update(p);
    }
    let mut outer = padded(0x5c);
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// AES-CBC with `iv` in front and PKCS#7 padding: how PDF encrypts AES strings and streams.
fn aes_encrypt(key: &[u8], iv: [u8; 16], data: &[u8]) -> Vec<u8> {
    let pad = 16 - data.len() % 16;
    let mut out = Vec::with_capacity(16 + data.len() + pad);
    out.extend_from_slice(&iv);
    out.extend_from_slice(data);
    out.extend(std::iter::repeat_n(pad as u8, pad));
    cbc(key, &iv, &mut out[16..]);
    out
}

/// Revision 6 password hash (ISO 32000-2, algorithm 2.B).
/// Every buffer holding the password, or a key made from it, is wiped when freed.
fn hash_r6(pw: &[u8], salt: &[u8], udata: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut k = Zeroizing::new(Sha256::digest(Zeroizing::new([pw, salt, udata].concat()).as_slice()).to_vec());
    let mut round = 0u32;
    loop {
        let mut k1 = Zeroizing::new(Vec::with_capacity(64 * (pw.len() + k.len() + udata.len())));
        for _ in 0..64 {
            k1.extend_from_slice(pw);
            k1.extend_from_slice(&k);
            k1.extend_from_slice(udata);
        }
        let iv: [u8; 16] = k[16..32].try_into().unwrap();
        cbc(&k[..16], &iv, &mut k1);
        let e = k1;
        let m = e[..16].iter().map(|&b| b as u32).sum::<u32>() % 3;
        k = Zeroizing::new(match m {
            0 => Sha256::digest(e.as_slice()).to_vec(),
            1 => Sha384::digest(e.as_slice()).to_vec(),
            _ => Sha512::digest(e.as_slice()).to_vec(),
        });
        round += 1;
        if round >= 64 && (*e.last().unwrap() as u32) <= round - 32 {
            break;
        }
    }
    k.truncate(32);
    k
}

/// Encrypts the strings and streams of objects as they are written. Its keys are wiped when it's
/// dropped.
pub struct Encryptor {
    key: Zeroizing<Vec<u8>>,
    dict: Dict,
    /// AES IVs: each the next count encrypted under this random key (unpredictable, never
    /// repeated), so making the encryptor is the one step that needs random numbers, and fails
    /// without them rather than encrypt with a zero IV.
    iv_key: Zeroizing<[u8; 32]>,
    ivs: std::sync::atomic::AtomicU64,
}

impl Encryptor {
    pub fn new(o: &EncryptOptions) -> Result<Encryptor> {
        if o.owner_password.is_empty() && o.user_password.is_empty() {
            return Err(Error::new(ErrorKind::InvalidArgument, "give a user password, an owner password, or both"));
        }
        let mut p: u32 = 0xFFFF_F0C0;
        for (on, bit) in [(o.print, 2), (o.modify, 3), (o.copy, 4), (o.annotate, 5), (o.fill_forms, 8), (o.accessibility, 9), (o.assemble, 10), (o.print_high_quality, 11)] {
            if on {
                p |= 1 << bit;
            }
        }
        let mut d = Dict::new();
        d.set("Filter", Obj::name(b"Standard"));
        d.set("P", Obj::Int(p as i32 as i64));
        let mut iv_key = Zeroizing::new([0u8; 32]);
        random(iv_key.as_mut_slice())?;
        let mut fk = Zeroizing::new([0u8; 32]);
        let mut salts = [0u8; 32];
        random(fk.as_mut_slice())?;
        random(&mut salts)?;
        let trunc = |s: &str| Zeroizing::new(s.as_bytes()[..s.len().min(127)].to_vec());
        let (up, op) = (trunc(&o.user_password), trunc(&o.owner_password));
        let (uvs, uks, ovs, oks) = (&salts[0..8], &salts[8..16], &salts[16..24], &salts[24..32]);
        let u = [hash_r6(&up, uvs, &[]).as_slice(), uvs, uks].concat();
        let mut ue = fk.to_vec();
        cbc(&hash_r6(&up, uks, &[]), &[0; 16], &mut ue);
        let ov = [hash_r6(&op, ovs, &u).as_slice(), ovs, oks].concat();
        let mut oe = fk.to_vec();
        cbc(&hash_r6(&op, oks, &u), &[0; 16], &mut oe);
        let mut perms = [0u8; 16];
        perms[..4].copy_from_slice(&p.to_le_bytes());
        perms[4..8].copy_from_slice(&[0xFF; 4]);
        perms[8] = if o.encrypt_metadata { b'T' } else { b'F' };
        perms[9..12].copy_from_slice(b"adb");
        random(&mut perms[12..])?;
        let c = aes::Aes256::new(&Array::from(*fk));
        let mut a = Array::from(perms);
        c.encrypt_block(&mut a);
        d.set("V", Obj::Int(5));
        d.set("R", Obj::Int(6));
        d.set("Length", Obj::Int(256));
        d.set("O", Obj::Str(ov));
        d.set("U", Obj::Str(u));
        d.set("OE", Obj::Str(oe));
        d.set("UE", Obj::Str(ue));
        d.set("Perms", Obj::Str(a.to_vec()));
        let mut cf = Dict::new();
        let mut std = Dict::new();
        std.set("CFM", Obj::name(b"AESV3"));
        std.set("AuthEvent", Obj::name(b"DocOpen"));
        std.set("Length", Obj::Int(32));
        cf.set("StdCF", std);
        d.set("CF", cf);
        d.set("StmF", Obj::name(b"StdCF"));
        d.set("StrF", Obj::name(b"StdCF"));
        if !o.encrypt_metadata {
            d.set("EncryptMetadata", Obj::Bool(false));
        }
        Ok(Encryptor { key: Zeroizing::new(fk.to_vec()), dict: d, iv_key, ivs: std::sync::atomic::AtomicU64::new(0) })
    }

    /// The `/Encrypt` dictionary to write.
    pub fn dict(&self) -> &Dict {
        &self.dict
    }

    pub fn min_version(&self) -> &'static str {
        "2.0"
    }

    /// The next AES IV.
    fn iv(&self) -> [u8; 16] {
        let n = self.ivs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut b = Array::from([0u8; 16]);
        b[..8].copy_from_slice(&n.to_le_bytes());
        aes::Aes256::new(&Array::from(*self.iv_key)).encrypt_block(&mut b);
        b.into()
    }

    /// Encrypt a string or stream (AES-256 uses the file key for every object).
    pub fn encrypt(&self, data: &[u8]) -> Vec<u8> {
        aes_encrypt(&self.key, self.iv(), data)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// `random` fails on this thread (the system's generator failing, for M-4's tests).
        pub(crate) static FAIL_RANDOM: Cell<bool> = const { Cell::new(false) };
    }

    fn options() -> EncryptOptions {
        EncryptOptions { user_password: "u".into(), owner_password: "o".into(), print: true, print_high_quality: true, modify: true, copy: true, annotate: true, fill_forms: true, accessibility: true, assemble: true, encrypt_metadata: true }
    }

    /// M-4 (security audit): with no random numbers there is no IV, and nothing is
    /// encrypted with an all-zero one instead.
    fn no_zero_iv_when_random_fails() {
        // The encryptor is made while there are random numbers; only the IV's turn fails.
        let e = Encryptor::new(&options()).unwrap();
        FAIL_RANDOM.with(|f| f.set(true));
        let out = e.encrypt(b"secret text");
        FAIL_RANDOM.with(|f| f.set(false));
        assert_ne!(&out[..16], &[0u8; 16], "encrypted with an all-zero IV");
    }

    /// M-4: an encrypted save with no random numbers fails, rather than writing a zero IV or ID.
    fn an_encrypted_save_fails_when_random_fails() {
        let objs = ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>", "<< /Type /Page /Parent 2 0 R /Contents 4 0 R >>", "<< /Length 13 >>\nstream\n(secret text)\nendstream"];
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offs.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let x = pdf.len();
        pdf.extend_from_slice(b"xref\n0 5\n0000000000 65535 f\r\n");
        for o in offs {
            pdf.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
        }
        pdf.extend_from_slice(format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n").as_bytes());
        let doc = crate::edit::open(std::sync::Arc::new(crate::util::Bytes::Owned(pdf)), None, None).unwrap();
        let o = crate::pdf::SaveOptions { mode: crate::pdf::SaveMode::Rewrite, encrypt: Some(options()), ..Default::default() };
        FAIL_RANDOM.with(|f| f.set(true));
        let r = doc.to_bytes(&o);
        FAIL_RANDOM.with(|f| f.set(false));
        assert!(r.is_err(), "saved encrypted without random numbers");
    }

    /// L-2 (security review): an encrypted document that opens without a password, saved as it
    /// was (`kept`, as the app, the CLI's redaction and the mobile library do), needs a random owner
    /// password; when the system's generator failed for it, `kept` was `None`, and the save wrote
    /// the document decrypted. (Failing for the whole save too, the save failed at its own.)
    fn a_kept_encryption_fails_the_save_rather_than_dropping_it() {
        let objs = ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>", "<< /Type /Page /Parent 2 0 R >>"];
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offs.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let x = pdf.len();
        pdf.extend_from_slice(b"xref\n0 4\n0000000000 65535 f\r\n");
        for o in offs {
            pdf.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
        }
        pdf.extend_from_slice(format!("trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n").as_bytes());
        let open = |b: Vec<u8>| crate::edit::open(std::sync::Arc::new(crate::util::Bytes::Owned(b)), None, None).unwrap();
        let mut owner_only = options();
        owner_only.user_password = String::new();
        let o = crate::pdf::SaveOptions { mode: crate::pdf::SaveMode::Rewrite, encrypt: Some(owner_only), ..Default::default() };
        let doc = open(open(pdf).to_bytes(&o).unwrap());
        FAIL_RANDOM.with(|f| f.set(true));
        let keep = kept(doc.source(0));
        FAIL_RANDOM.with(|f| f.set(false));
        let saved = keep.and_then(|keep| doc.to_bytes(&crate::pdf::SaveOptions { encrypt: keep, ..Default::default() }));
        assert!(saved.map_or(true, |b| b.windows(8).any(|w| w == b"/Encrypt")), "saved without its encryption");
    }

    /// A restricted document opened with its user password and saved encrypted as it was (`kept`,
    /// as Reduce File Size, redaction and the apps' saves do): that password became the owner
    /// password too, so anyone with it could lift the restrictions (a reader gives the owner
    /// password every right). The owner password is kept only when it's the one given.
    #[test]
    fn a_kept_encryption_gives_the_user_password_no_owner_rights() {
        let objs = ["<< /Type /Catalog /Pages 2 0 R >>", "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 200 200] >>", "<< /Type /Page /Parent 2 0 R >>"];
        let mut pdf = b"%PDF-1.7\n".to_vec();
        let mut offs = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offs.push(pdf.len());
            pdf.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let x = pdf.len();
        pdf.extend_from_slice(b"xref\n0 4\n0000000000 65535 f\r\n");
        for o in offs {
            pdf.extend_from_slice(format!("{o:010} 00000 n\r\n").as_bytes());
        }
        pdf.extend_from_slice(format!("trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n").as_bytes());
        let open = |b: Vec<u8>, pw: Option<&str>| crate::edit::open(std::sync::Arc::new(crate::util::Bytes::Owned(b)), pw, None).unwrap();
        let mut restricted = options();
        (restricted.copy, restricted.modify) = (false, false);
        let locked = open(pdf, None).to_bytes(&crate::pdf::SaveOptions { mode: crate::pdf::SaveMode::Rewrite, encrypt: Some(restricted), ..Default::default() }).unwrap();
        for (given, owner) in [("u", false), ("o", true)] {
            let doc = open(locked.clone(), Some(given));
            assert_eq!(doc.source(0).opened_with_owner_password(), owner, "opened with {given:?}: the original's owner password");
            let keep = kept(doc.source(0)).unwrap();
            let copy = open(doc.to_bytes(&crate::pdf::SaveOptions { encrypt: keep, ..Default::default() }).unwrap(), Some(given));
            assert_eq!(copy.source(0).opened_with_owner_password(), owner, "opened with {given:?}: the copy's owner password");
            assert_eq!(copy.source(0).trailer.permissions, doc.source(0).trailer.permissions, "opened with {given:?}: the permissions");
        }
    }

    /// M-4 (security audit), L-2 (security review): nothing is encrypted with a zero IV, an encrypted save fails, and one keeping its encryption fails rather than dropping it, when there are no random numbers.
    #[test]
    fn no_zero_iv_or_id_when_random_fails() {
        let cases: &[(&str, fn())] = &[
            ("no_zero_iv_when_random_fails", no_zero_iv_when_random_fails),
            ("an_encrypted_save_fails_when_random_fails", an_encrypted_save_fails_when_random_fails),
            ("a_kept_encryption_fails_the_save_rather_than_dropping_it", a_kept_encryption_fails_the_save_rather_than_dropping_it),
        ];
        for (name, case) in cases {
            eprintln!("case: {name}");
            case();
        }
    }
}
