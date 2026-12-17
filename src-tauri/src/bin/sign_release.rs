use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand_core::OsRng;
use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const DOMAIN_PREFIX: &[u8] = b"zapret-ui-release-v1:";

fn sha256_file(path: &Path) -> Result<[u8; 32], String> {
    let mut file =
        fs::File::open(path).map_err(|e| format!("Не удалось открыть {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Ошибка чтения {}: {e}", path.display()))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = [0u8; 32];
    out.copy_from_slice(&digest);
    Ok(out)
}

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push_str(&format!("{b:02x}"));
    }
    s
}

fn signing_payload(digest: &[u8; 32]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(DOMAIN_PREFIX.len() + 32);
    msg.extend_from_slice(DOMAIN_PREFIX);
    msg.extend_from_slice(digest);
    msg
}

fn load_signing_key(path: &Path) -> Result<SigningKey, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Не удалось прочитать приватный ключ {}: {e}", path.display()))?;
    let trimmed = raw
        .trim()
        .strip_prefix("ed25519-priv:")
        .unwrap_or(raw.trim());
    let decoded = B64
        .decode(trimmed)
        .map_err(|e| format!("Некорректный base64 приватного ключа: {e}"))?;
    let secret: [u8; 32] = decoded
        .try_into()
        .map_err(|_| "Приватный ключ Ed25519 должен быть длиной ровно 32 байта.".to_string())?;
    Ok(SigningKey::from_bytes(&secret))
}

fn cmd_keygen(key_path: &Path) -> Result<(), String> {
    if key_path.exists() {
        return Err(format!(
            "Файл ключа уже существует: {}. Удалите его вручную, если действительно хотите перегенерировать ключ.",
            key_path.display()
        ));
    }
    if let Some(parent) = key_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Не удалось создать папку {}: {e}", parent.display()))?;
    }
    let signing_key = SigningKey::generate(&mut OsRng);
    let verifying_key = signing_key.verifying_key();

    let priv_text = format!("ed25519-priv:{}\n", B64.encode(signing_key.to_bytes()));
    let pub_b64 = B64.encode(verifying_key.to_bytes());

    fs::write(key_path, priv_text)
        .map_err(|e| format!("Не удалось записать приватный ключ: {e}"))?;

    let pub_path = key_path.with_extension("pub");
    let _ = fs::write(&pub_path, format!("ed25519-pub:{pub_b64}\n"));

    println!("PRIVATE_KEY={}", key_path.display());
    println!("PUBLIC_KEY_B64={pub_b64}");
    Ok(())
}

fn cmd_pubkey(key_path: &Path) -> Result<(), String> {
    let signing_key = load_signing_key(key_path)?;
    let pub_b64 = B64.encode(signing_key.verifying_key().to_bytes());
    println!("PUBLIC_KEY_B64={pub_b64}");
    Ok(())
}

fn cmd_sign(key_path: &Path, files: &[PathBuf]) -> Result<(), String> {
    if files.is_empty() {
        return Err("Укажите хотя бы один файл для подписи.".to_string());
    }
    let signing_key = load_signing_key(key_path)?;
    let mut sums_lines: Vec<String> = Vec::new();
    let mut first_dir: Option<PathBuf> = None;

    for file in files {
        let digest = sha256_file(file)?;
        let payload = signing_payload(&digest);
        let sig = signing_key.sign(&payload);
        let sig_b64 = B64.encode(sig.to_bytes());

        let sig_path = PathBuf::from(format!("{}.sig", file.display()));
        fs::write(&sig_path, format!("ed25519:{sig_b64}\n"))
            .map_err(|e| format!("Не удалось записать {}: {e}", sig_path.display()))?;

        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| file.display().to_string());
        let hex = to_hex(&digest);
        sums_lines.push(format!("{hex}  {name}"));

        if first_dir.is_none() {
            first_dir = file.parent().map(Path::to_path_buf);
        }

        println!("OK signed: {} -> {}", file.display(), sig_path.display());
        println!("   sha256: {hex}");
    }

    if let Some(dir) = first_dir {
        let sums_path = dir.join("SHA256SUMS.txt");
        let sums_body = format!("{}\n", sums_lines.join("\n"));
        fs::write(&sums_path, &sums_body)
            .map_err(|e| format!("Не удалось записать SHA256SUMS.txt: {e}"))?;

        let sums_digest = sha256_file(&sums_path)?;
        let sums_sig = signing_key.sign(&signing_payload(&sums_digest));
        let sums_sig_path = dir.join("SHA256SUMS.txt.sig");
        fs::write(
            &sums_sig_path,
            format!("ed25519:{}\n", B64.encode(sums_sig.to_bytes())),
        )
        .map_err(|e| format!("Не удалось записать SHA256SUMS.txt.sig: {e}"))?;

        println!("OK manifest: {}", sums_path.display());
        println!("OK manifest sig: {}", sums_sig_path.display());
    }

    Ok(())
}

fn cmd_verify(pub_b64: &str, file: &Path, sig_path: &Path) -> Result<(), String> {
    let clean_pub = pub_b64.trim().strip_prefix("ed25519-pub:").unwrap_or(pub_b64.trim());
    let pub_bytes: [u8; 32] = B64
        .decode(clean_pub)
        .map_err(|e| format!("Некорректный base64 публичного ключа: {e}"))?
        .try_into()
        .map_err(|_| "Публичный ключ должен быть длиной 32 байта.".to_string())?;
    let verifying_key = VerifyingKey::from_bytes(&pub_bytes)
        .map_err(|e| format!("Некорректный публичный ключ Ed25519: {e}"))?;

    let sig_raw = fs::read_to_string(sig_path)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", sig_path.display()))?;
    let clean_sig = sig_raw
        .trim()
        .strip_prefix("ed25519:")
        .unwrap_or(sig_raw.trim());
    let sig_bytes: [u8; 64] = B64
        .decode(clean_sig)
        .map_err(|e| format!("Некорректный base64 подписи: {e}"))?
        .try_into()
        .map_err(|_| "Подпись Ed25519 должна быть длиной 64 байта.".to_string())?;
    let sig = Signature::from_bytes(&sig_bytes);

    let digest = sha256_file(file)?;
    let payload = signing_payload(&digest);
    verifying_key
        .verify_strict(&payload, &sig)
        .map_err(|_| "Подпись НЕДЕЙСТВИТЕЛЬНА!".to_string())?;

    println!("VERIFIED OK: {}", file.display());
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let res = match args.first().map(String::as_str) {
        Some("keygen") if args.len() == 2 => cmd_keygen(Path::new(&args[1])),
        Some("pubkey") if args.len() == 2 => cmd_pubkey(Path::new(&args[1])),
        Some("sign") if args.len() >= 3 => {
            let files: Vec<PathBuf> = args[2..].iter().map(PathBuf::from).collect();
            cmd_sign(Path::new(&args[1]), &files)
        }
        Some("verify") if args.len() == 4 => {
            cmd_verify(&args[1], Path::new(&args[2]), Path::new(&args[3]))
        }
        _ => Err(
            "Использование:\n  sign_release keygen <private_key_path>\n  sign_release pubkey <private_key_path>\n  sign_release sign <private_key_path> <file1> [file2...]\n  sign_release verify <public_key_b64> <file> <sig_file>"
                .to_string(),
        ),
    };

    match res {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Ошибка: {e}");
            ExitCode::FAILURE
        }
    }
}
