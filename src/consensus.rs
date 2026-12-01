use sha2::{Digest, Sha256};

use crate::blockchain::Block;

const WORK_PREFIX: &str = "000";

// The stored hash is the result of this calculation, so it is excluded from the input.
pub fn block_hash(block: &Block) -> String {
    let data = bincode::serialize(&(
        block.timestamp,
        &block.prev_hash,
        block.nonce,
        &block.transactions,
    ))
    .expect("block fields are serializable");
    format!("{:x}", Sha256::digest(data))
}

pub fn find_proof_of_work(block: &mut Block) {
    loop {
        let candidate = block_hash(block);
        if candidate.starts_with(WORK_PREFIX) {
            block.hash = candidate;
            return;
        }
        block.nonce += 1;
    }
}

pub fn verify_proof_of_work(block: &Block) -> bool {
    block.hash.starts_with(WORK_PREFIX) && block.hash == block_hash(block)
}
