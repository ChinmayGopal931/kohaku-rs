use alloy::{primitives::U256, providers::Provider, signers::local::PrivateKeySigner};
use kohaku_fork_kit::{Fork, tornado_artifacts};
use kohaku_tornadocash::{
    Asset, Deposit, Pool, Withdrawal,
    merkle_tree::{MerkleTree, MerkleTreeExt},
};
use kohaku_tornadocash_circuit::CircuitArtifacts;
use kohaku_tornadocash_relayer::Relayer;
use kohaku_tornadocash_syncer::{Syncer, rpc::RpcSyncer};

#[tokio::test]
#[ignore = "run with `cargo test --release -- --ignored`"]
async fn test_relayer_withdraw() -> Result<(), anyhow::Error> {
    let fork = Fork::spawn().await?;
    let provider = fork.provider();
    let p = fork.tornado_pool(10_u128.pow(17)).await?;
    let pool = Pool::new(
        fork.chain_id(),
        p.address,
        Asset::ETH,
        p.denomination_wei,
        0,
        None,
    );
    let relayer_instance = fork.tornado_relayer(&p).await?;
    let relayer = Relayer::new(relayer_instance.url().as_str().trim_end_matches('/'));

    // Deposit a note
    let deposit = Deposit::new(&pool, rand::random());
    let note = deposit.note.clone();
    provider
        .send_transaction(deposit.call().into())
        .await?
        .watch()
        .await?;

    // Construct a TornadoProvider
    let syncer = RpcSyncer::new(provider.clone());

    // Sync a Merkle tree against the provider
    let mut tree = MerkleTree::new();
    let snapshots = syncer.sync(std::slice::from_ref(&pool), ..).await?;
    tree.splice_events(&snapshots[0])?;

    // Withdraw the note via the relayer
    let recipient = PrivateKeySigner::random().address();
    let gas_price = provider.get_gas_price().await?;
    let payer = relayer.quote(&pool, gas_price, U256::ZERO).await?;
    let merkle_proof = tree.note_proof(&note)?;
    let withdrawal = Withdrawal::new(&pool, note, recipient)
        .with_payer(payer)
        .prove(
            &merkle_proof,
            &CircuitArtifacts::from_bytes(tornado_artifacts()?)?,
            &mut rand::rng(),
        )?;

    let receipt = relayer.withdraw(withdrawal).await?;
    let tx_hash = relayer
        .await_confirmation(&provider, &receipt)
        .await?
        .unwrap();

    // Assert transaction was successful
    let tx_receipt = provider.get_transaction_receipt(tx_hash).await?;
    assert!(tx_receipt.is_some(), "Transaction receipt should exist");
    let tx_receipt = tx_receipt.unwrap();
    assert!(tx_receipt.status(), "Transaction should succeed");

    // Assert recipient balance
    let balance = provider.get_balance(recipient).await?;
    assert!(
        balance > U256::ZERO,
        "Recipient balance should be non-zero after relayer withdrawal"
    );

    Ok(())
}
