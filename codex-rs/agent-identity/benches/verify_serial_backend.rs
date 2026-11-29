use ed25519_dalek::Signer;
use ed25519_dalek::SigningKey;

fn main() {
    let fixture_key = SigningKey::from_bytes(&[7; 32]);
    let message = b"plan routing dependency verification";
    let signature = fixture_key.sign(message);
    fixture_key
        .verifying_key()
        .verify_strict(message, &signature)
        .expect("the fixture signature should verify");
}
