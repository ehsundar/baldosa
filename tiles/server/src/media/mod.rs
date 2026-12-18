//! The media upkeep (`media/docs/media-pipeline.md`): pictures are uploaded to and processed by the CMS
//! (ADR-0029); Baldosa renders its tile sizes from the CMS's masters (`crate::ads`) and its daily
//! cleanup deletes pictures no listing uses and superseded documents.

pub mod cleanup;
