//! Topic 0 of each event, the keccak256 of its signature (EVENTS.md 3). The values are EVENTS.md 3's tables; the
//! tests recompute each from its signature.

use alloy_primitives::{B256, b256};

// 3.1 Book (emitter `book`)

/// `Placed(address,uint256)`.
pub const PLACED: B256 =
    b256!("0x7f83844ee16ab57c95950569409b49b833951c60a7115c84e39987ff2e753728");

/// `Modified(address,uint256)`.
pub const MODIFIED: B256 =
    b256!("0x432339483776f6e7267e74f376bd6eaf0155e0b9c400b17b8e1d6fbeac911f11");

/// `Cancelled(address,uint256)`.
pub const CANCELLED: B256 =
    b256!("0x36ea5cd5608625e789af0282eecdb4eae1cb7c1cf6d0ec3f9a84f35be850260b");

/// `Claimed(address,uint256,uint256)`.
pub const CLAIMED: B256 =
    b256!("0x987d620f307ff6b94d58743cb7a7509f24071586a77759b77c2d4e29f75a2f9a");

/// `Ops(address,bytes)`.
pub const OPS: B256 = b256!("0x86f39e3ee163e612125dabc54fde9c7173712b1f2d6729c0aee67d15908ce802");

/// `Take(uint48,address,uint256,uint256,uint256,uint256,bytes)`.
pub const TAKE: B256 = b256!("0x4c07ba3db217ac137e823b21232f1dc5d592a06e096514b0682c75aca3b1366f");

/// `BatchUpdated(address,uint256,uint256,uint256)`.
pub const BATCH_UPDATED: B256 =
    b256!("0x99fceb7e0de7f843a7ff80d07364bf82da8b377aa39c929313d0af88a3292cc3");

/// `MarketListed(uint32,address,address,uint256)`.
pub const MARKET_LISTED: B256 =
    b256!("0x22791d779fdf6dde978ee722bbd48f442cd63d0216ef35e14d7364a77e56dc07");

/// `ProprietaryMarketListed(uint32,address,address)`.
pub const PROPRIETARY_MARKET_LISTED: B256 =
    b256!("0x1cf7ebd0df34dfa912122b4e4d6b655e43fb3f89420eb75eb6f99c41d2caf2b2");

/// `ProprietaryListerSet(address,bool)`.
pub const PROPRIETARY_LISTER_SET: B256 =
    b256!("0x6842c9b6b037156aaca0fde99c99252c2900ad3c7424c93d28c7d7ae1aa83df2");

/// `MarketConfigSet(uint32,uint16,uint256)`.
pub const MARKET_CONFIG_SET: B256 =
    b256!("0x8858f728c58765da9f71295b82cd76a93856fd0420308a3959652b00cf645855");

/// `PoolWarmed(uint48,uint32,uint256)`.
pub const POOL_WARMED: B256 =
    b256!("0x6b64c95717b24600b26cd28cd4ad47e1655e28fc43279e001a77a8fc00b83ecb");

/// `Deposit(address,address,uint256)`.
pub const DEPOSIT: B256 =
    b256!("0x5548c837ab068cf56a2c2479df0882a4922fd203edb7517321831d95078c5f62");

/// `Withdraw(address,address,address,uint256)`.
pub const WITHDRAW: B256 =
    b256!("0x3115d1449a7b732c986cba18244e897a450f61e1bb8d589cd2e69e6c8924f9f7");

/// `FeesCollected(address,address,uint256)`.
pub const FEES_COLLECTED: B256 =
    b256!("0x9bcb6d1f38f6800906185471a11ede9a8e16200853225aa62558db6076490f2d");

/// `Flash(address,address,uint256)`.
pub const FLASH: B256 = b256!("0x906595173063a4a05d98c6119db3f6cab149f39633cd334c4fd39ed6705bb93b");

/// `FeeRecipientSet(address)`.
pub const FEE_RECIPIENT_SET: B256 =
    b256!("0xbf9a9534339a9d6b81696e05dcfb614b7dc518a31d48be3cfb757988381fb323");

/// `ListingFeeSet(uint80)`.
pub const LISTING_FEE_SET: B256 =
    b256!("0xbda594370e092f4d9d38d9e1be37f5f224bc27cd6fc0958b42368df7e2904ea5");

/// `GlobalFeeFloorSet(uint24)`.
pub const GLOBAL_FEE_FLOOR_SET: B256 =
    b256!("0xe558cf0bb8489c74f598d3dee3551ea3ee2eb4924fac23ffa7c3b2579843f74f");

/// `PairFeeFloorSet(address,address,uint24)`.
pub const PAIR_FEE_FLOOR_SET: B256 =
    b256!("0x91c01e0cbf9328f9e4d09df2fc850c0b9cce21cad73fb023877bb87ba52f8f74");

/// `PairFeeFloorLifted(address,address)`.
pub const PAIR_FEE_FLOOR_LIFTED: B256 =
    b256!("0x92c0dc1c1b1a44c2b224ad8e4b578e1ce0c01a4f8e5099ead4cf2f996cc1cc6c");

/// `GlobalMakerShareSet(uint16)`.
pub const GLOBAL_MAKER_SHARE_SET: B256 =
    b256!("0x27953b5b6bb1527b4510bd6485c67db51e23e92ebb28205810df2fc2d5611446");

/// `PairMakerShareSet(address,address,uint16)`.
pub const PAIR_MAKER_SHARE_SET: B256 =
    b256!("0x9063a8df0506185f9e40342ac75e4ef96c9197459a33ab13b101a1e049570ebb");

/// `PairMakerShareLifted(address,address)`.
pub const PAIR_MAKER_SHARE_LIFTED: B256 =
    b256!("0x6209291487cf2f5ff740df77a2a26eb5a2cbca59d1a143ef671419f6781081fb");

/// `OwnerProposed(address)`.
pub const OWNER_PROPOSED: B256 =
    b256!("0x35b5da26a401fdbef2e1cfabeec2c10a6121d56f136be501a393c284cdd1af58");

/// `OwnerSet(address)`.
pub const OWNER_SET: B256 =
    b256!("0x50146d0e3c60aa1d17a70635b05494f864e86144a2201275021014fbf08bafe2");

// 3.2 Router (emitter `router`)

/// `Swept(address,address,uint256,uint256)`.
pub const SWEPT: B256 = b256!("0x8496dda4d04919fec296be83f4d7d178dafb7c0d3abe1553c092f1466e8f2928");

// 3.4 Broker factory and clones

/// `BrokerCreated(address,address)`.
pub const BROKER_CREATED: B256 =
    b256!("0x82e236eed06c342a7b36699a4d41811b412ac571be337ec29dd1b0573187ed61");

/// `Initialized(address)`.
pub const CLONE_INITIALIZED: B256 =
    b256!("0x908408e307fc569b417f6cbec5d5a06f44a0a505ac0479b47d421a4b2fd6a1e6");

/// `PausedSet(bool)`.
pub const PAUSED_SET: B256 =
    b256!("0x40db37ff5c0bdc2c427fbb2078c8f24afea940abac0e3c23bb4ea3bf2da2b212");

/// `DelegateAdded(address,uint256)`.
pub const DELEGATE_ADDED: B256 =
    b256!("0xea230cdda4ad29de0529d49bb502497d3776eab9b0546fa48eeef831e34254d7");

/// `DelegateUpdated(address,bool,uint16,uint64)`.
pub const DELEGATE_UPDATED: B256 =
    b256!("0xa99c0f93b1da9322c4ba316e2eeb5ea633343cf4642dfea1a40241cf6fec7287");

/// `DelegateRetired(address,uint64)`.
pub const DELEGATE_RETIRED: B256 =
    b256!("0xbf6d0cd9c73cb70526621db0cd0beded27f8cb9ca79c371d7c77970787c1909b");

/// `MarketPermission(address,uint64,uint32,bool)`.
pub const MARKET_PERMISSION: B256 =
    b256!("0x9ac23325071c17f430ce481c2679247542de9612d563033b4b297ba35341c955");

/// `DelegateInflowSet(address,address,uint256,uint64,bool)`.
pub const DELEGATE_INFLOW_SET: B256 =
    b256!("0xcb7b946091a1219264ef86cb03afbdf66937f66380e370010282b829d4784a9b");

/// `Deposited(address,address,uint256)`.
pub const DEPOSITED: B256 =
    b256!("0x8752a472e571a816aea92eec8dae9baf628e840f4929fbcc2d155e6233ff68a7");

/// `Withdrew(address,address,uint256)`.
pub const WITHDREW: B256 =
    b256!("0x0472be967f9a37138dfea1875af44784cafb79f92044ab33d7d6958eddd9ca6c");

/// `Rescued(address,address,uint256)`.
pub const RESCUED: B256 =
    b256!("0x3af790fafda720819b2fc6e15090606e81154e0ac9a92d38ecad006d99d20ecc");

/// `NoncesInvalidated(address,uint256)`.
pub const NONCES_INVALIDATED: B256 =
    b256!("0xaefdcbe44d08205b5c786d467d3fca2574658a4eaec5260b508e4a9a8191c9ee");

// 3.5 Strategy factory and strategies

/// `StrategyCreated(address,address,address)`.
pub const STRATEGY_CREATED: B256 =
    b256!("0x27b29fd8831617ae32cc016e8e7b6f137c66cffd9bd505cd913acc6c0eeb8449");

/// `Initialized(address,address)`.
pub const STRATEGY_INITIALIZED: B256 =
    b256!("0x3cd5ec01b1ae7cfec6ca1863e2cd6aa25d6d1702825803ff2b7cc95010fffdc2");

/// `PolicySet((bool,uint112))`.
pub const POLICY_SET: B256 =
    b256!("0x93fc2589905b129a20b6fbe7511e20c5e14436885e56ffe7c9d5093b63fae0a5");

/// `PairSet(uint32,uint256)`.
pub const PAIR_SET: B256 =
    b256!("0x809a2afd0dd16c83fed1408d710e835175f9ce9df58e16776bce74b78bc171b2");

/// `PairCancelled(uint32,uint256)`.
pub const PAIR_CANCELLED: B256 =
    b256!("0xde1e1325b6b53d85fff35c805511080fbe803a603595f834cf4cf945bf8a9bfe");

/// `Flipped(address,uint32,uint256)`.
pub const FLIPPED: B256 =
    b256!("0x0ec7138e88e68ca5b520eee64b1a9486e8ba2e0fd025abdb339d15070783429a");

// 3.6 Tokens

/// `Transfer(address,address,uint256)`.
pub const TRANSFER: B256 =
    b256!("0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef");

#[cfg(test)]
mod tests {
    use alloy_primitives::keccak256;

    use super::*;

    /// Each event's signature and its topic 0.
    const SIGNATURES: [(&str, B256); 46] = [
        ("Placed(address,uint256)", PLACED),
        ("Modified(address,uint256)", MODIFIED),
        ("Cancelled(address,uint256)", CANCELLED),
        ("Claimed(address,uint256,uint256)", CLAIMED),
        ("Ops(address,bytes)", OPS),
        (
            "Take(uint48,address,uint256,uint256,uint256,uint256,bytes)",
            TAKE,
        ),
        (
            "BatchUpdated(address,uint256,uint256,uint256)",
            BATCH_UPDATED,
        ),
        (
            "MarketListed(uint32,address,address,uint256)",
            MARKET_LISTED,
        ),
        (
            "ProprietaryMarketListed(uint32,address,address)",
            PROPRIETARY_MARKET_LISTED,
        ),
        ("ProprietaryListerSet(address,bool)", PROPRIETARY_LISTER_SET),
        ("MarketConfigSet(uint32,uint16,uint256)", MARKET_CONFIG_SET),
        ("PoolWarmed(uint48,uint32,uint256)", POOL_WARMED),
        ("Deposit(address,address,uint256)", DEPOSIT),
        ("Withdraw(address,address,address,uint256)", WITHDRAW),
        ("FeesCollected(address,address,uint256)", FEES_COLLECTED),
        ("Flash(address,address,uint256)", FLASH),
        ("FeeRecipientSet(address)", FEE_RECIPIENT_SET),
        ("ListingFeeSet(uint80)", LISTING_FEE_SET),
        ("GlobalFeeFloorSet(uint24)", GLOBAL_FEE_FLOOR_SET),
        (
            "PairFeeFloorSet(address,address,uint24)",
            PAIR_FEE_FLOOR_SET,
        ),
        ("PairFeeFloorLifted(address,address)", PAIR_FEE_FLOOR_LIFTED),
        ("GlobalMakerShareSet(uint16)", GLOBAL_MAKER_SHARE_SET),
        (
            "PairMakerShareSet(address,address,uint16)",
            PAIR_MAKER_SHARE_SET,
        ),
        (
            "PairMakerShareLifted(address,address)",
            PAIR_MAKER_SHARE_LIFTED,
        ),
        ("OwnerProposed(address)", OWNER_PROPOSED),
        ("OwnerSet(address)", OWNER_SET),
        ("Swept(address,address,uint256,uint256)", SWEPT),
        ("BrokerCreated(address,address)", BROKER_CREATED),
        ("Initialized(address)", CLONE_INITIALIZED),
        ("PausedSet(bool)", PAUSED_SET),
        ("DelegateAdded(address,uint256)", DELEGATE_ADDED),
        (
            "DelegateUpdated(address,bool,uint16,uint64)",
            DELEGATE_UPDATED,
        ),
        ("DelegateRetired(address,uint64)", DELEGATE_RETIRED),
        (
            "MarketPermission(address,uint64,uint32,bool)",
            MARKET_PERMISSION,
        ),
        (
            "DelegateInflowSet(address,address,uint256,uint64,bool)",
            DELEGATE_INFLOW_SET,
        ),
        ("Deposited(address,address,uint256)", DEPOSITED),
        ("Withdrew(address,address,uint256)", WITHDREW),
        ("Rescued(address,address,uint256)", RESCUED),
        ("NoncesInvalidated(address,uint256)", NONCES_INVALIDATED),
        ("StrategyCreated(address,address,address)", STRATEGY_CREATED),
        ("Initialized(address,address)", STRATEGY_INITIALIZED),
        ("PolicySet((bool,uint112))", POLICY_SET),
        ("PairSet(uint32,uint256)", PAIR_SET),
        ("PairCancelled(uint32,uint256)", PAIR_CANCELLED),
        ("Flipped(address,uint32,uint256)", FLIPPED),
        ("Transfer(address,address,uint256)", TRANSFER),
    ];

    /// Spec: EVENTS 3.1 to 3.6 (each topic 0 is the keccak256 of its signature)
    #[test]
    fn topics_are_the_keccak_of_their_signatures() {
        for (signature, topic) in SIGNATURES {
            assert_eq!(keccak256(signature), topic, "{signature}");
        }
    }
}
