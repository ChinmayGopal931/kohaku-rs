use std::sync::Arc;

use alloy::{
    primitives::{U256, address},
    providers::Provider,
    sol,
};
use kohaku_fork_kit::Fork;
use kohaku_railgun::{
    account::signer::RailgunSigner, builder::RailgunBuilder, caip::AssetId,
    chain_config::ChainConfig, transact::Spend,
};
use kohaku_railgun_sync::RpcSyncer;
use rand::random;
use tracing::info;

sol! {
    #[sol(rpc)]
    // WETH interface
    contract WETH {
        function approve(address guy, uint256 wad) external returns (bool);
        function balanceOf(address input) external view returns (uint256);
        function deposit() external payable;
    }
}

/// Tests a full transact flow, including shielding, transferring, and unshielding.
///
/// This integration test ensures that the entire transact flow works correctly using
/// the public `RailgunWallet` interface. Includes internal syncing, tx building, UTXO
/// management, and UTXO proof generation.
///
/// This integration test DOES NOT verify any TXID or POI functionality.
#[tokio::test]
#[ignore = "requires local Anvil and circuit artifacts"]
#[allow(clippy::too_many_lines)]
async fn test_transact_utxo() {
    info!("Deploying railgun");
    let fork = Fork::spawn().await.unwrap();
    let provider = fork.provider();
    let d = fork.railgun().await.unwrap();
    let chain = ChainConfig::new(
        fork.chain_id(),
        d.smart_wallet,
        d.fee_bps,
        d.relay_adapt,
        d.weth,
        0,
        0,
        "",
        "",
        Vec::<String>::new(),
        None,
        None,
    );
    let weth = AssetId::Erc20(chain.wrapped_base_token);

    let weth_contract = WETH::new(chain.wrapped_base_token, provider.clone());

    info!("Setting up railgun");
    let syncer = Arc::new(
        RpcSyncer::new(chain.clone(), provider.clone())
            .with_batch_size(1000)
            .with_batch_delay(std::time::Duration::ZERO),
    );
    let mut railgun = RailgunBuilder::new(chain.clone(), provider.clone())
        .with_utxo_syncer(syncer)
        .build()
        .await
        .unwrap();

    info!("Setting up accounts");
    let account_1 =
        kohaku_railgun::account::signer::PrivateKeySigner::new_evm(random(), random(), chain.id);
    let account_2 =
        kohaku_railgun::account::signer::PrivateKeySigner::new_evm(random(), random(), chain.id);
    railgun.register(account_1.clone()).await.unwrap();
    railgun.register(account_2.clone()).await.unwrap();

    // Wrap some native tokens into WETH
    weth_contract
        .deposit()
        .value(U256::from(2_000_000))
        .send()
        .await
        .unwrap()
        .get_receipt()
        .await
        .unwrap();

    // Test Shielding
    info!("Testing shielding");
    weth_contract
        .approve(chain.railgun_smart_wallet, U256::from(2_000_000))
        .send()
        .await
        .unwrap()
        .get_receipt()
        .await
        .unwrap();

    let shield_tx = railgun
        .shield()
        .shield(account_1.address(), weth, 1_000_000)
        .build(&mut rand::rng())
        .unwrap();

    for tx in shield_tx {
        provider
            .send_transaction(tx)
            .await
            .unwrap()
            .get_receipt()
            .await
            .unwrap();
    }

    railgun.sync().await.unwrap();
    let balance_1 = railgun.balance(account_1.address()).await;
    let balance_2 = railgun.balance(account_2.address()).await;

    assert_eq!(
        balance_1.iter().find(|e| e.asset == weth).map(|e| e.amount),
        Some(997_500)
    );
    assert_eq!(
        balance_2.iter().find(|e| e.asset == weth).map(|e| e.amount),
        None
    );

    // Test shield native
    info!("Testing shielding native");
    let shield_tx = railgun
        .shield()
        .shield_native(account_1.address(), 100_000)
        .build(&mut rand::rng())
        .unwrap();

    for tx in shield_tx {
        provider
            .send_transaction(tx)
            .await
            .unwrap()
            .get_receipt()
            .await
            .unwrap();
    }

    railgun.sync().await.unwrap();
    let balance_1 = railgun.balance(account_1.address()).await;
    let balance_2 = railgun.balance(account_2.address()).await;

    assert_eq!(
        balance_1.iter().find(|e| e.asset == weth).map(|e| e.amount),
        Some(1_097_250)
    );
    assert_eq!(
        balance_2.iter().find(|e| e.asset == weth).map(|e| e.amount),
        None
    );

    // Test Transfer of one chosen note, not an amount selected inside prove.
    info!("Testing transfer");
    let mut chosen = Vec::new();
    let mut covering = 0u128;
    for annotated in railgun.unspent_notes(account_1.address()).await {
        if annotated.note.asset != weth {
            continue;
        }
        covering += annotated.note.value;
        chosen.push(annotated.note);
        if covering >= 5_000 {
            break;
        }
    }
    let spend = Spend::try_new(account_1.clone(), chosen)
        .unwrap()
        .transfer(account_2.address(), 5_000, "test transfer")
        .unwrap()
        .with_change(&mut rand::rng())
        .unwrap();
    let transfer_tx = railgun
        .transactions()
        .prove(&[spend], &mut rand::rng())
        .await
        .unwrap();

    provider
        .send_transaction(transfer_tx.tx_data)
        .await
        .unwrap()
        .get_receipt()
        .await
        .unwrap();

    railgun.sync().await.unwrap();
    let balance_1 = railgun.balance(account_1.address()).await;
    let balance_2 = railgun.balance(account_2.address()).await;

    assert_eq!(
        balance_1.iter().find(|e| e.asset == weth).map(|e| e.amount),
        Some(1_092_250)
    );
    assert_eq!(
        balance_2.iter().find(|e| e.asset == weth).map(|e| e.amount),
        Some(5_000)
    );

    // Test Unshielding
    info!("Testing unshielding");
    let spends = railgun
        .transactions()
        .unshield_amount(
            account_1.clone(),
            address!("0xe03747a83E600c3ab6C2e16dd1989C9b419D3a86"),
            weth,
            1_000,
            &mut rand::rng(),
        )
        .await
        .unwrap();
    let unshield_tx = railgun
        .transactions()
        .prove(&spends, &mut rand::rng())
        .await
        .unwrap();

    provider
        .send_transaction(unshield_tx.tx_data)
        .await
        .unwrap()
        .get_receipt()
        .await
        .unwrap();

    railgun.sync().await.unwrap();
    let balance_1 = railgun.balance(account_1.address()).await;
    let balance_2 = railgun.balance(account_2.address()).await;
    let balance_eoa = weth_contract
        .balanceOf(address!("0xe03747a83E600c3ab6C2e16dd1989C9b419D3a86"))
        .call()
        .await
        .unwrap();

    assert_eq!(
        balance_1.iter().find(|e| e.asset == weth).map(|e| e.amount),
        Some(1_091_250)
    );
    assert_eq!(
        balance_2.iter().find(|e| e.asset == weth).map(|e| e.amount),
        Some(5_000)
    );
    assert_eq!(balance_eoa, 998);
}
