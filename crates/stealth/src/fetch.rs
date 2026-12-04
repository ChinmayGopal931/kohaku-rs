use std::ops::RangeInclusive;

use alloy::{
    primitives::{Address, B256, Bytes, U256},
    providers::Provider,
    rpc::types::{Filter, Log},
    sol_types::SolEvent,
    transports::TransportError,
};
use futures::{Stream, TryStreamExt, stream};
use kohaku_rpc_provider::StreamedEvent;
pub use kohaku_rpc_provider::StreamedEventConfig;
use pqsa_core::StealthScheme;
use pqsa_per_payment::SchemeId3;
use thiserror::Error;

use crate::{
    abis::IERC5564Announcer::Announcement as AnnouncementEvent, contracts::Deployment,
    scheme3::Announcement,
};

/// An announcement from an ERC-5564 log.
#[derive(Clone, Debug)]
pub struct AnnouncementRecord {
    pub announcement: Announcement,
    /// Full ERC-5564 metadata, including the view tag and any sender-supplied data.
    /// The scanner does not validate the application data.
    pub metadata: Bytes,
    pub caller: Address,
    pub block_number: u64,
    pub block_hash: B256,
    pub transaction_hash: B256,
    pub log_index: u64,
}

impl AnnouncementRecord {
    #[must_use]
    pub fn stealth_address(&self) -> Address {
        Address::from(self.announcement.stealth_address)
    }
}

#[derive(Clone, Debug)]
pub enum FetchEvent {
    Announcement(AnnouncementRecord),
    /// Follows all announcements in a completed range, including ranges with no announcements.
    RangeFetched {
        range: RangeInclusive<u64>,
        /// Logs that could not be decoded or had invalid scheme 3 payloads.
        rejected_logs: usize,
    },
}

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum FetchError {
    #[error(transparent)]
    Rpc(#[from] TransportError),
    #[error("RPC is connected to chain {actual}; deployment expects chain {expected}")]
    WrongChain { expected: u64, actual: u64 },
    #[error("invalid RPC log at block {block_number:?}, index {log_index:?}: {reason}")]
    InvalidLog {
        block_number: Option<u64>,
        log_index: Option<u64>,
        reason: &'static str,
    },
}

/// Streams announcements.
/// Uses [`StreamedEvent`] for chunking, concurrency and retries.
/// Both range endpoints are inclusive. The range is limited to `deployment.deployed_block`
/// through the latest block read on first poll. Use `from_block..=u64::MAX` to scan to that
/// block. Undecodable logs and invalid scheme 3 payloads are skipped and counted in
/// [`FetchEvent::RangeFetched`].
/// Emits one `RangeFetched` for the actual range after all logs are processed, even if none match.
/// If the limited range is empty, the stream ends without querying logs or emitting a range.
///
/// # Errors
///
/// Ends after one error, without `RangeFetched`.
/// On error or cancellation, replay the range and deduplicate any logs already received.
pub fn fetch_announcements(
    provider: &impl Provider,
    deployment: Deployment,
    range: RangeInclusive<u64>,
    config: StreamedEventConfig,
) -> impl Stream<Item = Result<FetchEvent, FetchError>> + '_ {
    stream::once(async move {
        let actual = provider.get_chain_id().await?;
        if actual != deployment.chain_id {
            return Err(FetchError::WrongChain {
                expected: deployment.chain_id,
                actual,
            });
        }
        let head = provider.get_block_number().await?;
        let from = (*range.start()).max(deployment.deployed_block);
        let to = (*range.end()).min(head);
        let filter = Filter::new()
            .address(deployment.announcer)
            .event_signature(AnnouncementEvent::SIGNATURE_HASH)
            .topic1(B256::from(U256::from(SchemeId3::SCHEME_ID)))
            .from_block(from)
            .to_block(to);
        let logs = Box::pin(StreamedEvent::new(provider, filter).config(config).stream());
        let range = (from <= to).then_some(from..=to);
        Ok::<_, FetchError>(stream::try_unfold(
            (logs, range, 0),
            |(mut logs, range, mut rejected_logs)| async move {
                let Some(range) = range else {
                    return Ok(None);
                };
                while let Some(log) = logs.try_next().await? {
                    if let Some(record) = decode_log(&log)? {
                        return Ok(Some((
                            FetchEvent::Announcement(record),
                            (logs, Some(range), rejected_logs),
                        )));
                    }
                    rejected_logs += 1;
                }
                Ok(Some((
                    FetchEvent::RangeFetched {
                        range,
                        rejected_logs,
                    },
                    (logs, None, rejected_logs),
                )))
            },
        ))
    })
    .try_flatten()
}

fn decode_log(log: &Log) -> Result<Option<AnnouncementRecord>, FetchError> {
    let (Some(block_number), Some(block_hash), Some(transaction_hash), Some(log_index)) = (
        log.block_number,
        log.block_hash,
        log.transaction_hash,
        log.log_index,
    ) else {
        return Err(FetchError::InvalidLog {
            block_number: log.block_number,
            log_index: log.log_index,
            reason: "expected a mined log",
        });
    };
    let Ok(decoded) = AnnouncementEvent::decode_log(&log.inner) else {
        return Ok(None);
    };
    let announcement = SchemeId3::announcement_from_bytes(
        &decoded.data.stealthAddress.into_array(),
        &decoded.data.ephemeralPubKey,
        &decoded.data.metadata,
    );
    Ok(announcement.map(|announcement| AnnouncementRecord {
        announcement,
        metadata: decoded.data.metadata,
        caller: decoded.data.caller,
        block_number,
        block_hash,
        transaction_hash,
        log_index,
    }))
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use alloy::{
        providers::{DynProvider, ProviderBuilder},
        transports::mock::Asserter,
    };
    use futures::pin_mut;

    use super::*;

    const ANNOUNCER: Address = Address::repeat_byte(0x33);
    const DEPLOYMENT: Deployment = Deployment {
        chain_id: 1,
        announcer: ANNOUNCER,
        registry: Address::ZERO,
        deployed_block: 0,
    };

    fn mock(head: u64) -> (DynProvider, Asserter) {
        let asserter = Asserter::new();
        asserter.push_success(&"0x1");
        asserter.push_success(&head);
        let provider = ProviderBuilder::new()
            .connect_mocked_client(asserter.clone())
            .erased();
        (provider, asserter)
    }

    fn log(block: u64, index: u64) -> Log {
        let event = AnnouncementEvent {
            schemeId: U256::from(SchemeId3::SCHEME_ID),
            stealthAddress: Address::repeat_byte(0xaa),
            caller: Address::repeat_byte(0xbb),
            ephemeralPubKey: vec![0x02; pqsa_per_payment::EPHEMERAL_PUB_KEY_BYTES].into(),
            metadata: vec![0].into(),
        };
        Log {
            inner: alloy::primitives::Log {
                address: ANNOUNCER,
                data: event.encode_log_data(),
            },
            block_number: Some(block),
            block_hash: Some(B256::repeat_byte(0x44)),
            transaction_hash: Some(B256::repeat_byte(0x55)),
            log_index: Some(index),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn fetch_announcements_limits_range_to_deployed_and_latest_block() {
        let (provider, asserter) = mock(5);
        asserter.push_success(&Vec::<Log>::new());
        asserter.push_success(&Vec::<Log>::new());
        let events = fetch_announcements(
            &provider,
            Deployment {
                deployed_block: 3,
                ..DEPLOYMENT
            },
            0..=u64::MAX,
            StreamedEventConfig {
                chunk_size: 2,
                ..Default::default()
            },
        )
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
        assert!(matches!(events.as_slice(), [
            FetchEvent::RangeFetched { range, rejected_logs: 0 },
        ] if range == &(3..=5)));
        assert!(asserter.read_q().is_empty());
    }

    #[tokio::test]
    async fn fetch_announcements_stops_at_requested_end_block() {
        let (provider, asserter) = mock(5);
        asserter.push_success(&Vec::<Log>::new());
        asserter.push_success(&vec![log(3, 0)]);
        let events = fetch_announcements(
            &provider,
            DEPLOYMENT,
            0..=3,
            StreamedEventConfig {
                chunk_size: 2,
                ..Default::default()
            },
        )
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
        assert!(matches!(events.as_slice(), [
            FetchEvent::Announcement(record),
            FetchEvent::RangeFetched { range, rejected_logs: 0 },
        ] if record.block_number == 3 && range == &(0..=3)));
        assert!(asserter.read_q().is_empty());
    }

    #[tokio::test]
    async fn fetch_announcements_skips_bad_payloads() {
        let (provider, asserter) = mock(3);
        let mut logs = vec![log(1, 0)];
        for (index, epk, metadata) in [
            (1, vec![0x02; 1120], vec![0]),
            (2, vec![0; 1121], vec![0]),
            (3, vec![0x02; 1122], vec![0]),
            (4, vec![0x02; 1121], vec![]),
        ] {
            let mut malformed = log(1, index);
            let event = AnnouncementEvent {
                schemeId: U256::from(SchemeId3::SCHEME_ID),
                stealthAddress: Address::ZERO,
                caller: Address::ZERO,
                ephemeralPubKey: epk.into(),
                metadata: metadata.into(),
            };
            malformed.inner.data = event.encode_log_data();
            logs.push(malformed);
        }
        logs.push(log(2, 0));
        asserter.push_success(&logs);
        let events =
            fetch_announcements(&provider, DEPLOYMENT, 1..=2, StreamedEventConfig::default())
                .try_collect::<Vec<_>>()
                .await
                .unwrap();
        let positions: Vec<_> = events
            .iter()
            .filter_map(|event| match event {
                FetchEvent::Announcement(record) => Some((record.block_number, record.log_index)),
                FetchEvent::RangeFetched { .. } => None,
            })
            .collect();
        assert_eq!(positions, vec![(1, 0), (2, 0)]);
        assert!(matches!(events.last(),
            Some(FetchEvent::RangeFetched { range, rejected_logs: 4 }) if range == &(1..=2)));
    }

    #[tokio::test]
    async fn fetch_announcements_skips_query_when_range_is_empty() {
        for (requested, deployed_block) in [
            (6..=u64::MAX, 0),
            (0..=2, 3),
            (RangeInclusive::new(3, 2), 0),
        ] {
            let (provider, asserter) = mock(5);
            let events = fetch_announcements(
                &provider,
                Deployment {
                    deployed_block,
                    ..DEPLOYMENT
                },
                requested,
                StreamedEventConfig::default(),
            )
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
            assert!(events.is_empty());
            assert!(asserter.read_q().is_empty());
        }
    }

    #[tokio::test]
    async fn fetch_announcements_only_returns_range_fetched_when_every_payload_is_rejected() {
        let (provider, asserter) = mock(1);
        let mut invalid = log(1, 0);
        let mut event = AnnouncementEvent::decode_log(&invalid.inner).unwrap().data;
        event.metadata = Bytes::new();
        invalid.inner.data = event.encode_log_data();
        asserter.push_success(&vec![invalid]);
        let events =
            fetch_announcements(&provider, DEPLOYMENT, 1..=1, StreamedEventConfig::default())
                .try_collect::<Vec<_>>()
                .await
                .unwrap();
        assert!(matches!(events.as_slice(), [
            FetchEvent::RangeFetched { range, rejected_logs: 1 },
        ] if range == &(1..=1)));
        assert!(asserter.read_q().is_empty());
    }

    #[tokio::test]
    async fn fetch_announcements_fails_on_wrong_chain() {
        let (provider, asserter) = mock(2);
        let events = fetch_announcements(
            &provider,
            Deployment {
                chain_id: 2,
                ..DEPLOYMENT
            },
            0..=2,
            StreamedEventConfig::default(),
        );
        pin_mut!(events);
        assert!(matches!(
            events.try_next().await,
            Err(FetchError::WrongChain {
                expected: 2,
                actual: 1
            })
        ));
        assert!(events.try_next().await.unwrap().is_none());
        assert_eq!(
            asserter.read_q().len(),
            1,
            "head response must remain unused"
        );
    }

    #[tokio::test]
    async fn fetch_announcements_skips_undecodable_event() {
        let (provider, asserter) = mock(0);
        let mut invalid = log(0, 1);
        invalid.inner.data = alloy::primitives::LogData::new_unchecked(
            invalid.topics().to_vec(),
            alloy::primitives::Bytes::default(),
        );
        asserter.push_success(&vec![log(0, 0), invalid, log(0, 2)]);
        let events =
            fetch_announcements(&provider, DEPLOYMENT, 0..=0, StreamedEventConfig::default())
                .try_collect::<Vec<_>>()
                .await
                .unwrap();
        assert!(matches!(events.as_slice(), [
            FetchEvent::Announcement(first),
            FetchEvent::Announcement(second),
            FetchEvent::RangeFetched { range, rejected_logs: 1 },
        ] if first.log_index == 0 && second.log_index == 2 && range == &(0..=0)));
        assert!(asserter.read_q().is_empty());
    }

    #[tokio::test]
    async fn fetch_announcements_stops_on_invalid_log() {
        let (provider, asserter) = mock(2);
        asserter.push_success(&vec![log(0, 0)]);
        let mut invalid = log(1, 0);
        invalid.transaction_hash = None;
        asserter.push_success(&vec![invalid]);
        asserter.push_success(&vec![log(2, 0)]);
        let events = fetch_announcements(
            &provider,
            DEPLOYMENT,
            0..=2,
            StreamedEventConfig {
                chunk_size: 1,
                max_concurrent: 1,
                ..Default::default()
            },
        );
        pin_mut!(events);
        assert!(matches!(events.try_next().await.unwrap(),
            Some(FetchEvent::Announcement(record)) if record.block_number == 0));
        assert!(matches!(
            events.try_next().await,
            Err(FetchError::InvalidLog { .. })
        ));
        assert!(events.try_next().await.unwrap().is_none());
        assert_eq!(asserter.read_q().len(), 1);
    }

    #[test]
    fn decode_log_rejects_log_missing_fields() {
        let valid = log(1, 0);
        let mut missing_block_number = valid.clone();
        missing_block_number.block_number = None;
        let mut missing_block_hash = valid.clone();
        missing_block_hash.block_hash = None;
        let mut missing_transaction_hash = valid.clone();
        missing_transaction_hash.transaction_hash = None;
        let mut missing_log_index = valid.clone();
        missing_log_index.log_index = None;
        for log in [
            missing_block_number,
            missing_block_hash,
            missing_transaction_hash,
            missing_log_index,
        ] {
            assert!(matches!(
                decode_log(&log),
                Err(FetchError::InvalidLog { .. })
            ));
        }
    }

    #[tokio::test]
    async fn fetch_announcements_stops_on_rpc_error() {
        let (provider, asserter) = mock(1);
        asserter.push_success(&vec![log(0, 0)]);
        asserter.push_failure_msg("internal error");
        let events = fetch_announcements(
            &provider,
            DEPLOYMENT,
            0..=1,
            StreamedEventConfig {
                chunk_size: 1,
                max_concurrent: 1,
                ..Default::default()
            },
        );
        pin_mut!(events);
        assert!(
            matches!(events.try_next().await.unwrap(), Some(FetchEvent::Announcement(record)) if record.block_number == 0)
        );
        assert!(matches!(events.try_next().await, Err(FetchError::Rpc(_))));
        assert!(events.try_next().await.unwrap().is_none());
        assert!(asserter.read_q().is_empty());
    }
}
