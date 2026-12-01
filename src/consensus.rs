use sha2::{Digest, Sha256};

use crate::blockchain::Block;

const WORK_PREFIX: &str = "000";

// The stored hash is the result of this calculation, so it is excluded from the input.
pub fn block_hash(block: &Block) -> String {
    let transactions: Vec<_> = block
        .transactions
        .iter()
        .map(|tx| (&tx.sender, &tx.receiver, tx.amount))
        .collect();
    let mut data = bincode::serde::encode_to_vec(
        (block.timestamp, &block.prev_hash, block.nonce, transactions),
        bincode::config::legacy(),
    )
    .expect("block fields are serializable");

    // Keep the original bytes for demo blocks. Signed blocks also commit to authorization.
    let authorizations: Vec<_> = block
        .transactions
        .iter()
        .enumerate()
        .filter_map(|(index, tx)| tx.authorization.as_ref().map(|auth| (index as u64, auth)))
        .collect();
    if !authorizations.is_empty() {
        bincode::serde::encode_into_std_write(authorizations, &mut data, bincode::config::legacy())
            .expect("authorizations are serializable");
    }
    hex::encode(Sha256::digest(data))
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

#[cfg(test)]
mod tests {
    use super::block_hash;
    use crate::blockchain::Block;

    #[test]
    fn preserves_the_bincode_1_block_hash() {
        let block: Block = serde_json::from_value(serde_json::json!({
            "timestamp": 42,
            "prev_hash": "66687aadf862bd776c8fc18b8e9f8e20089714856ee233b3902a591d0d5f2925",
            "hash": "",
            "nonce": 7,
            "transactions": [{"sender": "", "receiver": "alice", "amount": 50}]
        }))
        .unwrap();

        assert_eq!(
            block_hash(&block),
            "0af9c3c6ea6bbf371e760519b3bc45a95eb56ff6b05cd274dab332a859f594a5"
        );
    }
}
