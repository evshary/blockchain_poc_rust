use std::collections::HashMap;

use secp256k1::PublicKey;
use serde::{Deserialize, Serialize};

use crate::account::Account;

pub const REWARD: u64 = 50;
pub const DEMO_TRANSFER: u64 = 10;
pub const MAX_PENDING: usize = 8;

pub fn valid_address(address: &str) -> bool {
    (1..=128).contains(&address.len()) && address.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Transaction {
    pub sender: String,
    pub receiver: String,
    pub amount: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authorization: Option<Authorization>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Authorization {
    sequence: u64,
    public_key: String,
    signature: String,
}

impl Transaction {
    pub fn demo(sender: &str, receiver: &str, amount: u64) -> Self {
        Self {
            sender: sender.to_owned(),
            receiver: receiver.to_owned(),
            amount,
            authorization: None,
        }
    }

    pub fn signed(wallet: &Account, receiver: &str, amount: u64, sequence: u64) -> Self {
        let mut tx = Self::demo(&wallet.address, receiver, amount);
        tx.authorization = Some(Authorization {
            sequence,
            public_key: hex::encode(wallet.public_key.serialize()),
            signature: hex::encode(wallet.sign_message(tx.signing_bytes(sequence).as_bytes())),
        });
        tx
    }

    fn signing_bytes(&self, sequence: u64) -> String {
        format!(
            "blockchain-poc/transfer/v1:{}:{}:{}:{sequence}",
            self.sender, self.receiver, self.amount
        )
    }

    fn verify_signature(&self, authorization: &Authorization) -> bool {
        let mut public_key = [0; 33];
        let mut signature = [0; 64];
        if hex::decode_to_slice(&authorization.public_key, &mut public_key).is_err()
            || hex::decode_to_slice(&authorization.signature, &mut signature).is_err()
            || Account::generate_address(&public_key) != self.sender
        {
            return false;
        }
        let Ok(public_key) = PublicKey::from_slice(&public_key) else {
            return false;
        };
        Account::verify_signature(
            &public_key,
            self.signing_bytes(authorization.sequence).as_bytes(),
            &signature,
        )
    }
}

#[derive(Default)]
pub struct Ledger<'a> {
    balances: HashMap<&'a str, u64>,
    sequences: HashMap<&'a str, u64>,
}

impl<'a> Ledger<'a> {
    pub fn balance(&self, address: &str) -> u64 {
        self.balances.get(address).copied().unwrap_or(0)
    }

    pub fn apply_block(&mut self, transactions: &'a [Transaction]) -> Result<(), &'static str> {
        let Some((reward, mut transfers)) = transactions.split_first() else {
            return Err("missing mining reward");
        };
        if !reward.sender.is_empty()
            || !valid_address(&reward.receiver)
            || reward.amount != REWARD
            || reward.authorization.is_some()
        {
            return Err("invalid mining reward");
        }
        *self.balances.entry(&reward.receiver).or_default() += REWARD;

        if let Some((demo, remaining)) = transfers.split_first() {
            if demo.authorization.is_none() {
                if demo.sender != reward.receiver
                    || !valid_address(&demo.receiver)
                    || demo.amount != DEMO_TRANSFER
                {
                    return Err("invalid demo transfer");
                }
                self.transfer(demo)?;
                transfers = remaining;
            }
        }
        if transfers.len() > MAX_PENDING {
            return Err("too many transfers in one block");
        }
        for tx in transfers {
            self.apply_signed(tx)?;
        }
        Ok(())
    }

    pub fn apply_signed(&mut self, tx: &'a Transaction) -> Result<(), &'static str> {
        let Some(authorization) = &tx.authorization else {
            return Err("missing signature");
        };
        if !valid_address(&tx.sender) || !valid_address(&tx.receiver) || tx.amount == 0 {
            return Err("invalid address or amount");
        }
        if !tx.verify_signature(authorization) {
            return Err("invalid signature");
        }
        let previous_sequence = self.sequences.get(tx.sender.as_str()).copied().unwrap_or(0);
        if authorization.sequence != previous_sequence + 1 {
            return Err("unexpected transaction sequence");
        }
        self.transfer(tx)?;
        self.sequences.insert(&tx.sender, authorization.sequence);
        Ok(())
    }

    fn transfer(&mut self, tx: &'a Transaction) -> Result<(), &'static str> {
        let sender = self.balances.entry(&tx.sender).or_default();
        *sender = sender
            .checked_sub(tx.amount)
            .ok_or("insufficient balance")?;
        *self.balances.entry(&tx.receiver).or_default() += tx.amount;
        Ok(())
    }
}
