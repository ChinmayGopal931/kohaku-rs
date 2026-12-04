use alloy::{
    providers::{Provider, RootProvider},
    signers::local::PrivateKeySigner,
};
use kohaku_fork_kit::{Fork, tornado_artifacts};
use kohaku_tornadocash::{
    Asset, Deposit, Pool, Withdrawal,
    merkle_tree::{MerkleTree, MerkleTreeExt},
};
use kohaku_tornadocash_circuit::CircuitArtifacts;
use kohaku_tornadocash_paymaster::TornadoPaymasterExt;
use kohaku_tornadocash_provider::TornadoProviderExt;
use kohaku_tornadocash_syncer::{Syncer, rpc::RpcSyncer};
use kohaku_userop_kit::{
    bundler::{Bundler, Pimlico},
    smart_account::{SIMPLE_7702_ACCOUNT_IMPLEMENTATION_V08, Simple7702Account},
};
use tracing::info;

#[tokio::test]
#[ignore = "run with `cargo test --release -- --ignored`"]
async fn test_tornadocash_paymaster() -> Result<(), anyhow::Error> {
    let fork = Fork::spawn().await?;
    let provider = fork.provider();
    let p = fork.tornado_pool(10_u128.pow(17)).with_paymaster().await?;
    let pool = Pool::new(
        fork.chain_id(),
        p.address,
        Asset::ETH,
        p.denomination_wei,
        0,
        p.paymaster,
    );

    // Deposit a note
    info!("Depositing into pool");
    let deposit = Deposit::new(&pool, rand::random());
    let note = deposit.note.clone();
    provider
        .send_transaction(deposit.call().into())
        .await?
        .watch()
        .await?;

    // Sync a Merkle tree against the provider
    let syncer = RpcSyncer::new(provider.clone());
    let mut tree = MerkleTree::new();
    let snapshots = syncer.sync(std::slice::from_ref(&pool), ..).await?;
    tree.splice_events(&snapshots[0])?;

    info!("Starting local alto bundler");
    let bundler = Pimlico::new(RootProvider::new_http(fork.alto().await?.url().clone()));

    // Sponsor a UserOp with the note
    info!("Withdrawing from pool with tornadocash paymaster");
    let owner = PrivateKeySigner::random();
    let smart_account = Simple7702Account::new(
        provider.clone(),
        owner.address(),
        SIMPLE_7702_ACCOUNT_IMPLEMENTATION_V08,
        fork.chain_id(),
    );

    let withdrawal = Withdrawal::new(&pool, note.clone(), owner.address());
    let withdrawal_merkle_proof = tree.note_proof(&withdrawal.note)?;
    let (userop, _fee) = bundler
        .prepare_tornado_withdrawal(
            &smart_account,
            withdrawal,
            &withdrawal_merkle_proof,
            &provider,
            &CircuitArtifacts::from_bytes(tornado_artifacts()?)?,
            &mut rand::rng(),
        )
        .await?;
    let pending = bundler
        .send_user_operation(&userop.sign(&owner).await?)
        .await?;
    let userop_receipt = pending.get_receipt().await?;
    info!("Userop receipt: {userop_receipt:?}");

    assert!(userop_receipt.success, "userop should succeed");
    assert!(
        provider.is_spent(&pool, note.nullifier_hash()).await?,
        "note should be spent"
    );

    Ok(())
}
