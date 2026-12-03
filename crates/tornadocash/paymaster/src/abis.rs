use alloy::sol;

sol!(
    #[sol(rpc)]
    contract TornadoPaymaster {
        function quoteWeiInToken(address feeToken, uint256 weiAmount) external view returns (uint256 tokenAmount);
        function SIMULATE_SLOT() external view returns (bytes32);
    }

    struct TornadoPaymasterData {
        address instance;
        bytes proof;
        bytes32 root;
        bytes32 nullifierHash;
        address recipient;
        uint256 fee;
    }
);
