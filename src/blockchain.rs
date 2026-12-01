use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::consensus;

const REWARD: u64 = 50;
const DEMO_TRANSFER: u64 = 10;
pub const MAX_MINED_BLOCKS: u32 = 100;

pub fn valid_address(address: &str) -> bool {
    (1..=128).contains(&address.len()) && address.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Transaction {
    sender: String,
    receiver: String,
    amount: u64,
}

#[derive(Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Block {
    pub timestamp: u64,
    pub prev_hash: String,
    pub hash: String,
    pub nonce: u64,
    pub(crate) transactions: Vec<Transaction>,
}

impl Block {
    fn genesis() -> Self {
        let mut block = Self {
            timestamp: 0,
            prev_hash: String::new(),
            hash: String::new(),
            nonce: 0,
            transactions: Vec::new(),
        };
        block.hash = consensus::block_hash(&block);
        block
    }

    fn valid_successor(&self, previous: &Self) -> bool {
        self.prev_hash == previous.hash
            && self.timestamp >= previous.timestamp
            && self.valid_transactions()
            && consensus::verify_proof_of_work(self)
    }

    fn valid_transactions(&self) -> bool {
        let Some((reward, transfers)) = self.transactions.split_first() else {
            return false;
        };
        if !reward.sender.is_empty() || !valid_address(&reward.receiver) || reward.amount != REWARD
        {
            return false;
        }

        match transfers {
            [] => true,
            [transfer] => {
                transfer.sender == reward.receiver
                    && valid_address(&transfer.receiver)
                    && transfer.amount == DEMO_TRANSFER
            }
            _ => false,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(transparent)]
pub struct Blockchain(Vec<Block>);

impl Blockchain {
    pub fn new() -> Self {
        Self(vec![Block::genesis()])
    }

    pub fn mine_next_block(&mut self, miner: &str, recipient: Option<&str>) {
        let previous = self.tip();
        let mut transactions = vec![Transaction {
            sender: String::new(),
            receiver: miner.to_owned(),
            amount: REWARD,
        }];
        if let Some(recipient) = recipient {
            transactions.push(Transaction {
                sender: miner.to_owned(),
                receiver: recipient.to_owned(),
                amount: DEMO_TRANSFER,
            });
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let mut block = Block {
            timestamp: now.max(previous.timestamp),
            prev_hash: previous.hash.clone(),
            hash: String::new(),
            nonce: 0,
            transactions,
        };
        consensus::find_proof_of_work(&mut block);
        self.0.push(block);
    }

    pub fn validate(&self) -> bool {
        self.0.len() <= MAX_MINED_BLOCKS as usize + 1
            && self.0.first() == Some(&Block::genesis())
            && self
                .0
                .windows(2)
                .all(|pair| pair[1].valid_successor(&pair[0]))
    }

    pub fn extends(&self, previous: &Self) -> bool {
        self.0.len() > previous.0.len() && self.0.starts_with(&previous.0)
    }

    pub fn height(&self) -> usize {
        self.0.len() - 1
    }

    pub fn tip(&self) -> &Block {
        self.0
            .last()
            .expect("validated chains contain a genesis block")
    }

    pub fn balance(&self, address: &str) -> i64 {
        self.0
            .iter()
            .flat_map(|block| &block.transactions)
            .map(|tx| {
                let credit = if tx.receiver == address {
                    tx.amount as i64
                } else {
                    0
                };
                let debit = if !tx.sender.is_empty() && tx.sender == address {
                    tx.amount as i64
                } else {
                    0
                };
                credit - debit
            })
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::Blockchain;

    #[test]
    fn mined_chain_round_trips_and_updates_balances() {
        let genesis = Blockchain::new();
        let mut chain = Blockchain::new();
        chain.mine_next_block("alice", Some("bob"));
        chain.mine_next_block("alice", None);

        let bytes = serde_json::to_vec(&chain).unwrap();
        let received: Blockchain = serde_json::from_slice(&bytes).unwrap();
        assert!(received.validate());
        assert!(received.extends(&genesis));
        assert!(!received.extends(&chain));
        assert_eq!(received.height(), 2);
        assert_eq!(received.balance("alice"), 90);
        assert_eq!(received.balance("bob"), 10);
    }

    #[test]
    fn uses_identical_genesis_on_every_node() {
        let left = Blockchain::new();
        let right = Blockchain::new();
        assert_eq!(left.tip(), right.tip());
        assert_eq!(left.height(), 0);
        assert!(left.validate());
        assert!(!Blockchain(Vec::new()).validate());
    }

    #[test]
    fn detects_tampering_after_mining() {
        let mut chain = Blockchain::new();
        chain.mine_next_block("alice", None);
        chain.0[1].transactions[0].receiver = "bob".to_owned();
        assert!(!chain.validate());
    }

    #[test]
    fn rejects_wrong_parent_even_with_valid_work() {
        let mut chain = Blockchain::new();
        chain.mine_next_block("alice", None);
        chain.0[1].prev_hash.clear();
        crate::consensus::find_proof_of_work(&mut chain.0[1]);
        assert!(!chain.validate());
    }

    #[test]
    fn rejects_invalid_reward_even_with_valid_work() {
        let mut chain = Blockchain::new();
        chain.mine_next_block("alice", None);
        chain.0[1].transactions[0].amount += 1;
        crate::consensus::find_proof_of_work(&mut chain.0[1]);
        assert!(!chain.validate());
    }
}
