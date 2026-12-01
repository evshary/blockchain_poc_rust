use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::{
    consensus,
    transaction::{Ledger, Transaction, DEMO_TRANSFER, MAX_PENDING, REWARD},
};

pub const MAX_MINED_BLOCKS: u32 = 100;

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
            && consensus::verify_proof_of_work(self)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(transparent)]
pub struct Blockchain {
    blocks: Vec<Block>,
}

pub struct ChainUpdate {
    pub common_height: usize,
    pub orphaned_transactions: Vec<Transaction>,
}

impl Blockchain {
    pub fn new() -> Self {
        Self {
            blocks: vec![Block::genesis()],
        }
    }

    pub fn mine_next_block(
        &mut self,
        miner: &str,
        recipient: Option<&str>,
        pending: Vec<Transaction>,
    ) {
        let previous = self.tip();
        let mut transactions = vec![Transaction::demo("", miner, REWARD)];
        if let Some(recipient) = recipient {
            transactions.push(Transaction::demo(miner, recipient, DEMO_TRANSFER));
        }
        transactions.extend(pending);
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
        self.blocks.push(block);
    }

    pub fn validate(&self) -> bool {
        self.blocks.len() <= MAX_MINED_BLOCKS as usize + 1
            && self.blocks.first() == Some(&Block::genesis())
            && self
                .blocks
                .windows(2)
                .all(|pair| pair[1].valid_successor(&pair[0]))
            && self.ledger().is_ok()
    }

    /// Every mined block represents the same fixed difficulty in this demo.
    pub fn adopt_longer_chain(
        &mut self,
        candidate: Self,
    ) -> Result<Option<ChainUpdate>, &'static str> {
        if candidate.blocks.len() <= self.blocks.len() {
            return Ok(None);
        }
        if !candidate.validate() {
            return Err("invalid chain snapshot");
        }

        let shared_blocks = self
            .blocks
            .iter()
            .zip(&candidate.blocks)
            .take_while(|(old, new)| old == new)
            .count();
        let previous = std::mem::replace(self, candidate);
        let orphaned_transactions = previous
            .blocks
            .into_iter()
            .skip(shared_blocks)
            .flat_map(|block| block.transactions)
            .filter(|tx| tx.authorization.is_some())
            .collect();

        Ok(Some(ChainUpdate {
            common_height: shared_blocks - 1,
            orphaned_transactions,
        }))
    }

    pub fn height(&self) -> usize {
        self.blocks.len() - 1
    }

    pub fn tip(&self) -> &Block {
        self.blocks
            .last()
            .expect("validated chains contain a genesis block")
    }

    pub fn balance(&self, address: &str) -> u64 {
        self.ledger().expect("validated chain").balance(address)
    }

    pub fn queue_transaction(
        &self,
        pending: &mut Vec<Transaction>,
        transaction: Transaction,
    ) -> Result<(), &'static str> {
        if pending.len() >= MAX_PENDING {
            return Err("transaction queue is full");
        }
        let mut ledger = self.ledger()?;
        for tx in pending.iter() {
            ledger.apply_signed(tx)?;
        }
        ledger.apply_signed(&transaction)?;
        pending.push(transaction);
        Ok(())
    }

    fn ledger(&self) -> Result<Ledger<'_>, &'static str> {
        let mut ledger = Ledger::default();
        for block in self.blocks.iter().skip(1) {
            ledger.apply_block(&block.transactions)?;
        }
        Ok(ledger)
    }
}

#[cfg(test)]
mod tests {
    use super::Blockchain;

    #[test]
    fn mined_chain_round_trips_and_updates_balances() {
        let mut observer = Blockchain::new();
        let mut chain = Blockchain::new();
        chain.mine_next_block("alice", Some("bob"), Vec::new());
        chain.mine_next_block("alice", None, Vec::new());

        let bytes = serde_json::to_vec(&chain).unwrap();
        assert!(serde_json::from_slice::<serde_json::Value>(&bytes)
            .unwrap()
            .is_array());
        let received: Blockchain = serde_json::from_slice(&bytes).unwrap();
        assert!(received.validate());
        assert!(observer.adopt_longer_chain(chain).unwrap().is_some());
        assert!(observer
            .adopt_longer_chain(serde_json::from_slice(&bytes).unwrap())
            .unwrap()
            .is_none());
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
        assert!(!Blockchain { blocks: Vec::new() }.validate());
    }

    #[test]
    fn detects_tampering_after_mining() {
        let mut chain = Blockchain::new();
        chain.mine_next_block("alice", None, Vec::new());
        chain.blocks[1].transactions[0].receiver = "bob".to_owned();
        assert!(!chain.validate());
    }

    #[test]
    fn rejects_a_matching_hash_below_the_required_difficulty() {
        let mut chain = Blockchain::new();
        chain.mine_next_block("alice", None, Vec::new());
        let block = &mut chain.blocks[1];
        while block.hash.starts_with("000") {
            block.nonce += 1;
            block.hash = crate::consensus::block_hash(block);
        }
        assert!(!chain.validate());
    }

    #[test]
    fn rejects_wrong_parent_even_with_valid_work() {
        let mut chain = Blockchain::new();
        chain.mine_next_block("alice", None, Vec::new());
        chain.blocks[1].prev_hash.clear();
        crate::consensus::find_proof_of_work(&mut chain.blocks[1]);
        assert!(!chain.validate());
    }

    #[test]
    fn rejects_invalid_reward_even_with_valid_work() {
        let mut chain = Blockchain::new();
        chain.mine_next_block("alice", None, Vec::new());
        chain.blocks[1].transactions[0].amount += 1;
        crate::consensus::find_proof_of_work(&mut chain.blocks[1]);
        assert!(!chain.validate());
    }
}
