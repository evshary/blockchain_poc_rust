use std::{
    fs,
    io::{self, Write},
};

use base58::ToBase58;
use ripemd::Ripemd160;
use secp256k1::{ecdsa, Message, PublicKey, SecretKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub struct AccountManager;
impl AccountManager {
    pub fn create_account(name: String) -> io::Result<Account> {
        let account = Account::new(name);

        AccountFile::save_account_to_file(&account)?;

        Ok(account)
    }

    pub fn load_account(name: String) -> Account {
        AccountFile::load_account_from_file(&name)
    }

    pub fn print_accounts() {
        let accounts = AccountFile::list_accounts();
        for account in accounts.iter() {
            println!("Account: {}", account.name);
            println!("Address: {}", account.address);
            println!("Public Key: {}", account.public_key);
            println!();
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AccountFile {
    name: String,
    address: String,
    public_key_hex: String,
    private_key_hex: String,
}

impl AccountFile {
    fn save_account_to_file(account: &Account) -> io::Result<()> {
        let account_file = AccountFile {
            name: account.name.clone(),
            address: account.address.clone(),
            public_key_hex: hex::encode(account.public_key.serialize()),
            private_key_hex: hex::encode(account.private_key.to_secret_bytes()),
        };

        let filename = format!("{}.json", account.name);
        let json = serde_json::to_vec_pretty(&account_file)?;
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&filename)
            .map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    io::Error::new(error.kind(), format!("{filename} already exists. Use the existing wallet or choose another name."))
                } else {
                    error
                }
            })?;
        file.write_all(&json)?;
        tracing::debug!(wallet = account.name, %filename, "wallet saved");
        Ok(())
    }

    fn load_account_from_file(name: &String) -> Account {
        let filename = format!("{name}.json");
        let data = fs::read_to_string(&filename).expect("Unable to read account file");
        let loaded_account: AccountFile =
            serde_json::from_str(&data).expect("Unable to parse account JSON");

        tracing::debug!(
            "Account '{}' is loaded from {} successfully!",
            name,
            filename
        );
        loaded_account.into_account()
    }

    fn into_account(self) -> Account {
        let private_key_bytes = hex::decode(self.private_key_hex).expect("Hex decode failed");
        let public_key_bytes = hex::decode(self.public_key_hex).expect("Hex decode failed");
        let private_key = SecretKey::from_secret_bytes(
            private_key_bytes
                .try_into()
                .expect("Invalid SecretKey length"),
        )
        .expect("Invalid SecretKey");
        let public_key = PublicKey::from_slice(&public_key_bytes).expect("Invalid PublicKey");

        Account {
            name: self.name,
            address: self.address,
            public_key,
            private_key,
        }
    }

    fn list_accounts() -> Vec<Account> {
        let mut accounts = Vec::new();
        let paths = fs::read_dir(".").expect("Unable to read directory");
        for path in paths {
            let path = path.expect("Unable to read path");
            if path.path().extension().unwrap_or_default() == "json" {
                let data = fs::read_to_string(path.path()).expect("Unable to read JSON file");
                if let Ok(wallet) = serde_json::from_str::<Self>(&data) {
                    accounts.push(wallet.into_account());
                }
            }
        }
        accounts
    }
}

pub struct Account {
    pub name: String,
    pub address: String,
    pub public_key: PublicKey,
    private_key: SecretKey,
}

impl Account {
    /// Create an account and write it to a file
    fn new(name: String) -> Account {
        // Generate keys
        let private_key = SecretKey::new(&mut secp256k1::rand::rng());
        let public_key = PublicKey::from_secret_key(&private_key);

        tracing::debug!("Public Key Hex: {:?}", public_key);

        // Genearte address
        let address = Account::generate_address(&public_key.serialize());
        tracing::debug!("Address: {}", address);

        Account {
            name,
            address,
            public_key,
            private_key,
        }
    }

    /// Generate a blockchain address from the public key
    ///
    /// Address format: 1 + 20 bytes + 4 bytes
    ///  1 byte: Address prefix (0x00)
    ///  20 bytes: Public key hash (RIPEMD-160)
    ///  4 bytes: Checksum (SHA256 x 2)
    /// Use base58 to encode the address
    ///
    pub fn generate_address(pubkey: &[u8]) -> String {
        // Calculate Public key hash (SHA-256 => RIPEMD-160)
        let sha256_hash = Sha256::digest(pubkey);
        let pubkey_hash = Ripemd160::digest(sha256_hash).to_vec();

        // Address prefix is 0x00
        let mut extended_pubkey_hash = vec![0x00];
        extended_pubkey_hash.extend(pubkey_hash);

        // Calculate checksum (SHA256 x 2)
        let checksum = &Sha256::digest(Sha256::digest(&extended_pubkey_hash))[0..4];

        // Add checksum
        let mut address_bytes = extended_pubkey_hash.clone();
        address_bytes.extend_from_slice(checksum);

        // Base58 encode
        address_bytes.to_base58()
    }

    /// Sign a message with the private key
    pub fn sign_message(&self, message: &[u8]) -> Vec<u8> {
        let message = Message::from_digest(Sha256::digest(message).into());

        let sig = ecdsa::sign(message, &self.private_key);
        sig.serialize_compact().to_vec()
    }

    /// Verify a message with the public key
    pub fn verify_signature(public_key: &PublicKey, message: &[u8], signature: &[u8]) -> bool {
        let message = Message::from_digest(Sha256::digest(message).into());

        let Ok(signature) = ecdsa::Signature::from_compact(signature) else {
            return false;
        };
        ecdsa::verify(&signature, message, public_key).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::Account;
    use crate::{blockchain::Blockchain, transaction::Transaction};

    #[test]
    fn rejects_a_mined_block_with_an_invalid_transaction_signature() {
        let wallet = Account::new("alice".to_owned());
        let mut chain = Blockchain::new();
        chain.mine_next_block(&wallet.address, None, Vec::new());

        let mut tx = Transaction::signed(&wallet, "bob", 20, 1);
        tx.receiver = "carol".to_owned();
        chain.mine_next_block("miner", None, vec![tx]);

        assert!(crate::consensus::verify_proof_of_work(chain.tip()));
        assert!(!chain.validate());
    }

    #[test]
    fn queues_signed_transfers_in_order_and_reserves_funds() {
        let wallet = Account::new("alice".to_owned());
        let mut chain = Blockchain::new();
        chain.mine_next_block(&wallet.address, None, Vec::new());
        let mut pending = Vec::new();

        let first = Transaction::signed(&wallet, "bob", 30, 1);
        let mut tampered = first.clone();
        tampered.amount = 31;
        assert_eq!(
            chain.queue_transaction(&mut pending, tampered),
            Err("invalid signature")
        );
        assert_eq!(
            chain.queue_transaction(&mut pending, Transaction::signed(&wallet, "bob", 51, 1)),
            Err("insufficient balance")
        );
        chain
            .queue_transaction(&mut pending, first.clone())
            .unwrap();
        assert_eq!(chain.balance("bob"), 0);
        assert_eq!(
            chain.queue_transaction(&mut pending, first.clone()),
            Err("unexpected transaction sequence")
        );
        assert_eq!(
            chain.queue_transaction(&mut pending, Transaction::signed(&wallet, "bob", 21, 2)),
            Err("insufficient balance")
        );
        chain
            .queue_transaction(&mut pending, Transaction::signed(&wallet, "bob", 20, 2))
            .unwrap();
        chain.mine_next_block("miner", None, pending);
        assert!(chain.validate());
        assert_eq!(chain.balance(&wallet.address), 0);
        assert_eq!(chain.balance("bob"), 50);

        chain.mine_next_block("miner", None, vec![first]);
        assert!(!chain.validate());
    }
}
