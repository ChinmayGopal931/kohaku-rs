use alloy::{
    primitives::{Address, U256},
    providers::Provider,
    signers::local::PrivateKeySigner,
};
use kohaku_fork_kit::{Fork, tornado_artifacts};
use kohaku_tornadocash::{
    Asset, Deposit, Pool, Withdrawal,
    merkle_tree::{MerkleTree, MerkleTreeExt},
};
use kohaku_tornadocash_circuit::CircuitArtifacts;

#[tokio::test]
#[ignore = "run with `cargo test --release -- --ignored`"]
async fn test_deposit() -> Result<(), anyhow::Error> {
    let fork = Fork::spawn().await?;
    let provider = fork.provider();
    let p = fork.tornado_pool(1000).await?;
    let pool = Pool::new(
        fork.chain_id(),
        p.address,
        Asset::ETH,
        p.denomination_wei,
        0,
        None,
    );

    // Deposit a note
    let deposit = Deposit::new(&pool, rand::random());
    provider
        .send_transaction(deposit.call().into())
        .await?
        .watch()
        .await?;

    // Assert recipient balance
    let balance = provider.get_balance(pool.address).await?;
    assert!(
        balance == U256::from(pool.amount_wei),
        "Pool balance should be non-zero"
    );

    Ok(())
}

#[tokio::test]
#[ignore = "run with `cargo test --release -- --ignored`"]
async fn test_withdraw() -> Result<(), anyhow::Error> {
    let fork = Fork::spawn().await?;
    let provider = fork.provider();
    let p = fork.tornado_pool(1000).await?;
    let pool = Pool::new(
        fork.chain_id(),
        p.address,
        Asset::ETH,
        p.denomination_wei,
        0,
        None,
    );

    // Deposit a note
    let mut commitments = Vec::new();
    let mut last_note = None;
    for _ in 0..5 {
        let deposit = Deposit::new(&pool, rand::random());
        let note = deposit.note.clone();
        commitments.push(note.commitment());
        last_note = Some(note);
        provider
            .send_transaction(deposit.call().into())
            .await?
            .watch()
            .await?;
    }
    let note = last_note.expect("at least one note was deposited");

    // Sync a Merkle tree against the provider
    let mut tree = MerkleTree::new();
    tree.splice(0, &commitments)?;

    // Withdraw the note
    let recipient: Address = PrivateKeySigner::random().address();
    let merkle_proof = tree.note_proof(&note)?;
    let withdrawal = Withdrawal::new(&pool, note, recipient).prove(
        &merkle_proof,
        &CircuitArtifacts::from_bytes(tornado_artifacts()?)?,
        &mut rand::rng(),
    )?;
    provider
        .send_transaction(withdrawal.call().into())
        .await?
        .watch()
        .await?;

    // Assert recipient balance
    let balance = provider.get_balance(recipient).await?;
    assert!(
        balance == U256::from(pool.amount_wei),
        "Recipient balance should be non-zero"
    );

    Ok(())
}
