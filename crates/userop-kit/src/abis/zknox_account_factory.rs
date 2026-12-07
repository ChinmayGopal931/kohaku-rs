//! ABI of the ZKNOX hybrid post-quantum account factory.

use alloy::sol;

sol! {
    #[sol(rpc)]
    interface ZknoxAccountFactory {
        function ENTRY_POINT() external view returns (address);
        function getAddress(bytes calldata preQuantumPubKey, bytes calldata postQuantumPubKey) external view returns (address);
        function createAccount(bytes calldata preQuantumPubKey, bytes calldata postQuantumPubKey) external returns (address);
    }
}
