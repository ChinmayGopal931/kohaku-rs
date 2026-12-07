use alloy::{
    dyn_abi::Eip712Domain,
    primitives::{Address, address},
    sol_types::eip712_domain,
};

/// The canonical EntryPoint address for 4337 v0.7
pub const ENTRY_POINT_07: Address = address!("0x0000000071727De22E5E9d8BAf0edAc6f37da032");
/// The canonical EntryPoint address for 4337 v0.8
pub const ENTRY_POINT_08: Address = address!("0x4337084D9E255Ff0702461CF8895CE9E3b5Ff108");
/// The canonical EntryPoint address for 4337 v0.9
pub const ENTRY_POINT_09: Address = address!("0x433709009B8330FDa32311DF1C2AFA402eD8D009");

/// The EIP-712 domain for a 4337 EntryPoint on the given chain ID.
pub const fn entry_point_domain(entry_point: Address, chain_id: u64) -> Eip712Domain {
    eip712_domain! {
        name: "ERC4337",
        version: "1",
        chain_id: chain_id,
        verifying_contract: entry_point,
    }
}
