// Copyright 2023 Greptime Team
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

include!("../generated/greptime.v1.region.rs");

#[cfg(test)]
mod test {
    use prost::Message;

    use crate::v1::region::region_request::Body as RegionRequest;
    use crate::v1::region::{
        CloseRequest, CompactRequest, CompactionTimeRange, InsertRequest, InsertRequests,
    };
    use crate::v1::TimeUnit;

    #[derive(Clone, PartialEq, Message)]
    struct LegacyCompactRequest {
        #[prost(uint64, tag = "1")]
        region_id: u64,
        #[prost(uint32, tag = "4")]
        parallelism: u32,
    }

    #[derive(Clone, PartialEq, Message)]
    struct LegacyInsertRequest {
        #[prost(uint64, tag = "1")]
        region_id: u64,
        #[prost(message, optional, tag = "2")]
        rows: Option<crate::v1::Rows>,
        #[prost(message, optional, tag = "3")]
        partition_expr_version: Option<crate::v1::PartitionExprVersion>,
    }

    /// A receiver that does not know body arm 24.
    #[derive(Clone, PartialEq, Message)]
    struct LegacyRegionRequest {
        #[prost(oneof = "LegacyRegionRequestBody", tags = "23")]
        body: Option<LegacyRegionRequestBody>,
    }

    #[derive(Clone, PartialEq, prost::Oneof)]
    enum LegacyRegionRequestBody {
        #[prost(message, tag = "23")]
        CancelCompaction(crate::v1::region::CancelCompactionRequest),
    }

    #[test]
    fn test_scan_bounds_v1_packed_ids_and_scalar_presence() {
        use crate::v1::region::{
            BatchScanBoundsRequest, BatchScanBoundsResponse, ScanBoundsEnvelope,
        };
        use crate::v1::SemanticType;

        // A v1 command with packed region IDs, a TAG binding and no work limit.
        let cmd = [
            0x08, 1, 0x12, 14, 0x10, 0, 0x1a, 2, 0, 1, 0x2a, 4, 0x08, 0, 0x10, 0, 0x38, 0,
        ];
        let envelope = ScanBoundsEnvelope::decode(&cmd[..]).unwrap();
        assert_eq!(envelope.version, 1);
        let request = BatchScanBoundsRequest::decode(envelope.payload.clone()).unwrap();
        assert_eq!(request.table_id, Some(0));
        assert_eq!(request.region_ids, [0, 1]);
        assert_eq!(request.column_bindings[0].column_id, Some(0));
        assert_eq!(
            request.column_bindings[0].semantic_type,
            Some(SemanticType::Tag as i32)
        );
        assert_eq!(request.timeout_micros, Some(0));
        assert_eq!(request.max_work_units, None);
        assert_eq!(request.encode_to_vec(), envelope.payload);
        assert_eq!(envelope.encode_to_vec(), cmd);

        // Region 0 has zero bounds, region 1 has unknown bounds, and work is explicitly zero.
        let payload = [
            0x0a, 8, 0x08, 0, 0x12, 4, 0x08, 0, 0x10, 0, 0x0a, 2, 0x08, 1, 0x10, 0,
        ];
        let response = BatchScanBoundsResponse::decode(&payload[..]).unwrap();
        assert_eq!(response.regions[0].region_id, Some(0));
        let bounds = response.regions[0].bounds.unwrap();
        assert_eq!(bounds.max_rows, Some(0));
        assert_eq!(bounds.scan_cost_bytes, Some(0));
        assert_eq!(response.regions[1].bounds, None);
        assert_eq!(response.consumed_work_units, Some(0));
        assert_eq!(response.encode_to_vec(), payload);
    }

    #[test]
    fn test_discard_pending_tails_wire_compatibility() {
        use crate::v1::region::{CancelCompactionRequest, DiscardPendingTailsRequest};

        // Body arm 24 with region_id 42 and datanode_id 7.
        let encoded = [0xc2, 0x01, 0x04, 0x08, 42, 0x10, 7];
        let request = crate::v1::region::RegionRequest {
            header: None,
            body: Some(RegionRequest::DiscardPendingTails(
                DiscardPendingTailsRequest {
                    region_id: 42,
                    datanode_id: 7,
                },
            )),
        };
        assert_eq!(encoded.to_vec(), request.encode_to_vec());
        assert_eq!(
            request,
            crate::v1::region::RegionRequest::decode(&encoded[..]).unwrap()
        );
        let legacy_decoded = LegacyRegionRequest::decode(&encoded[..]).unwrap();
        assert!(legacy_decoded.body.is_none());

        // Body arm 23 with region_id 43 and task_id "task", as legacy senders encode it.
        let legacy_encoded = [
            0xba, 0x01, 0x08, 0x08, 43, 0x12, 0x04, b't', b'a', b's', b'k',
        ];
        let new_decoded = crate::v1::region::RegionRequest::decode(&legacy_encoded[..]).unwrap();
        assert_eq!(
            Some(RegionRequest::CancelCompaction(CancelCompactionRequest {
                region_id: 43,
                task_id: "task".to_string(),
            })),
            new_decoded.body
        );
        assert_eq!(legacy_encoded.to_vec(), new_decoded.encode_to_vec());
    }

    #[test]
    fn test_build_index_options_wire_compatibility() {
        use crate::v1::region::{build_index_request, BuildIndexRequest};

        // Legacy requests contain only the region ID and retain SST behavior.
        let legacy = BuildIndexRequest::decode(&[0x08, 42][..]).unwrap();
        assert_eq!(42, legacy.region_id);
        assert!(legacy.options.is_none());
        assert_eq!(vec![0x08, 42], legacy.encode_to_vec());

        for options in [
            build_index_request::Options::SstIndex(Default::default()),
            build_index_request::Options::SeriesIndex(Default::default()),
        ] {
            let request = BuildIndexRequest {
                region_id: 42,
                options: Some(options),
            };
            assert_eq!(
                request,
                BuildIndexRequest::decode(request.encode_to_vec().as_slice()).unwrap()
            );
        }
    }

    #[test]
    fn test_insert_skip_wal_wire_compatibility() {
        let legacy = LegacyInsertRequest {
            region_id: 42,
            rows: Some(crate::v1::Rows::default()),
            partition_expr_version: Some(crate::v1::PartitionExprVersion { value: 7 }),
        };
        let decoded = InsertRequest::decode(legacy.encode_to_vec().as_slice()).unwrap();
        assert_eq!(
            InsertRequest {
                region_id: legacy.region_id,
                rows: legacy.rows.clone(),
                partition_expr_version: legacy.partition_expr_version,
                skip_wal: false,
            },
            decoded
        );
        assert_eq!(legacy.encode_to_vec(), decoded.encode_to_vec());

        for skip_wal in [false, true] {
            let request = InsertRequest {
                skip_wal,
                ..decoded.clone()
            };
            let encoded = request.encode_to_vec();
            assert_eq!(request, InsertRequest::decode(encoded.as_slice()).unwrap());
            assert_eq!(
                legacy,
                LegacyInsertRequest::decode(encoded.as_slice()).unwrap()
            );
        }
    }

    #[test]
    fn test_region_request_name() {
        let request = RegionRequest::Inserts(InsertRequests { requests: vec![] });
        assert_eq!("Inserts", request.as_ref());
    }

    #[test]
    fn test_compact_request_time_range_round_trip() {
        let request = CompactRequest {
            region_id: 42,
            time_range: Some(CompactionTimeRange {
                start: 1_767_225_600_000,
                end: 1_769_904_000_000,
                time_unit: TimeUnit::Millisecond as i32,
            }),
            ..Default::default()
        };

        let decoded = CompactRequest::decode(request.encode_to_vec().as_slice()).unwrap();
        assert_eq!(request, decoded);
    }

    #[test]
    fn test_compact_request_time_range_wire_compatibility() {
        let new_request = CompactRequest {
            region_id: 42,
            parallelism: 4,
            time_range: Some(CompactionTimeRange {
                start: 1_767_225_600,
                end: 1_769_904_000,
                time_unit: TimeUnit::Second as i32,
            }),
            ..Default::default()
        };
        let legacy_decoded =
            LegacyCompactRequest::decode(new_request.encode_to_vec().as_slice()).unwrap();
        assert_eq!(42, legacy_decoded.region_id);
        assert_eq!(4, legacy_decoded.parallelism);

        let legacy_request = LegacyCompactRequest {
            region_id: 43,
            parallelism: 2,
        };
        let new_decoded =
            CompactRequest::decode(legacy_request.encode_to_vec().as_slice()).unwrap();
        assert_eq!(43, new_decoded.region_id);
        assert_eq!(2, new_decoded.parallelism);
        assert!(new_decoded.time_range.is_none());
    }

    #[test]
    fn test_close_request_flush_on_close() {
        let request = CloseRequest {
            region_id: 42,
            flush_on_close: true,
        };

        assert!(request.flush_on_close);
    }

    #[test]
    fn test_clear_caches_wire_compatibility() {
        use crate::v1::region::ClearCachesRequest;

        // Body arm 26 with empty targets (default clear).
        let empty_encoded = [0xd2, 0x01, 0x00];
        let empty_request = crate::v1::region::RegionRequest {
            header: None,
            body: Some(RegionRequest::ClearCaches(ClearCachesRequest {
                targets: vec![],
            })),
        };
        assert_eq!(empty_encoded.to_vec(), empty_request.encode_to_vec());
        assert_eq!(
            empty_request,
            crate::v1::region::RegionRequest::decode(&empty_encoded[..]).unwrap()
        );
        let legacy_decoded = LegacyRegionRequest::decode(&empty_encoded[..]).unwrap();
        assert!(legacy_decoded.body.is_none());

        // Body arm 26 with explicit cache targets.
        let targeted_encoded = [
            0xd2, 0x01, 0x10, 0x0a, 0x08, b's', b's', b't', b'_', b'm', b'e', b't', b'a', 0x0a,
            0x04, b'p', b'a', b'g', b'e',
        ];
        let targeted_request = crate::v1::region::RegionRequest {
            header: None,
            body: Some(RegionRequest::ClearCaches(ClearCachesRequest {
                targets: vec!["sst_meta".to_string(), "page".to_string()],
            })),
        };
        assert_eq!(targeted_encoded.to_vec(), targeted_request.encode_to_vec());
        assert_eq!(
            targeted_request,
            crate::v1::region::RegionRequest::decode(&targeted_encoded[..]).unwrap()
        );
        let legacy_targeted = LegacyRegionRequest::decode(&targeted_encoded[..]).unwrap();
        assert!(legacy_targeted.body.is_none());
        assert_eq!(
            "ClearCaches",
            targeted_request.body.as_ref().unwrap().as_ref()
        );
    }
}
