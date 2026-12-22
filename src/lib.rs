// Copyright 2026 Metaversal Corporation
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

//! # sneeze - the guest-side SDK for Sneeze WASM modules
//!
//! A module talks to the engine through exactly one host import (`Sneeze.Call`)
//! and a handful of exports. This crate hides that ABI behind typed objects:
//! a [`HOST`] handed to your [`INSTANCE`] at `Open` (a `&HOST`, persistent for
//! that fabric's lifetime), from which you reach [`CONSOLE`], [`STORAGE`],
//! [`DATA`], [`SERVICES`], [`NETWORK`], [`SCENE`], and [`FABRIC`] (the node-tree
//! API); build nodes with [`SNEEZE_ABI_MAPOBJECT`] and mutate them through
//! [`NODE`], and fetch over HTTP with [`REQUEST`].
//!
//! ```ignore
//! use sneeze::*;
//!
//! struct MY_MODULE;
//! impl INSTANCE for MY_MODULE
//! {
//!    fn Open (pHost: &HOST)
//!    {
//!       pHost.Console ().Log ("hello from wasm");
//!
//!       let mut root = SNEEZE_ABI_MAPOBJECT::Physical ();
//!       root.Name ("Stool").Reference ("assets/Stool.glb");
//!       pHost.Fabric ().Node_Root (&root);
//!    }
//! }
//!
//! sneeze::instance! (MY_MODULE);
//! ```
//!
//! The ABI contract is `sdk/include/sneeze_abi.h`; this crate mirrors it.

#![allow(non_snake_case, non_upper_case_globals, non_camel_case_types, dead_code, unused_parens)]

pub mod abi;
mod ffi;
mod objects;
mod mapobject;
mod mapservice;
mod moment;
mod snapshot;

use nanoserde::DeJson;

pub use abi::{SNEEZE_OBJECTIX_CLASS, SNEEZE_OBJECTIX_COMPOSE, SNEEZE_OBJECTIX_INDEX, SNEEZE_OBJECTIX_ERROR, SNEEZE_OBJECTIX_IDENTITY};
pub use abi::{eSNEEZE_ABI_SILO_SCOPE, eSNEEZE_ABI_TIMER_UNIT, eSNEEZE_ABI_CHRONO_ZONE, eSNEEZE_ABI_CHRONO_SCALE};
pub use abi::{eSNEEZE_ABI_REQUEST_VERB, eSNEEZE_ABI_REQUEST_STATE, eSNEEZE_ABI_SOCKET_STATE, eSNEEZE_ABI_IO_STATE};
pub use objects::{CHRONO, CONSOLE, DATA, FABRIC, HOST, IO, NETWORK, NODE, PERFORMANCE, REQUEST, SCENE, SERVICES, SOCKET, STORAGE, TIMER, VIEWPORT};
pub use mapobject::SNEEZE_ABI_MAPOBJECT;
pub use mapservice::MAP_SERVICE;
pub use moment::MOMENT;
pub use snapshot::{LOCATION, RESOURCE, CONTAINER, SIGNATURE, AGENT, MODULE};

use snapshot::SNAPSHOT_DATA;

// ---------------------------------------------------------------------------
// The parsed Open snapshot, held privately for the life of the module instance.
// A module never touches it directly; it reads the typed views off its HOST
// (Location/Resource/Signature/Agent/Container). Single-threaded wasm, written
// once by the generated Open before user code runs, read-only thereafter.
// ---------------------------------------------------------------------------

static mut SNAPSHOT_STORE: Option<SNAPSHOT_DATA> = None;

pub (crate) fn Snapshot () -> &'static SNAPSHOT_DATA
{
   unsafe
   {
      let pStore = &mut *core::ptr::addr_of_mut! (SNAPSHOT_STORE);

      if pStore.is_none ()
      {
         *pStore = Some (SNAPSHOT_DATA::default ());
      }

      pStore.as_ref ().unwrap ()
   }
}

#[doc(hidden)]
pub fn Snapshot_Load (pSnapshot: SNAPSHOT)
{
   unsafe
   {
      let pStore = &mut *core::ptr::addr_of_mut! (SNAPSHOT_STORE);

      *pStore = Some (pSnapshot.Parse ());
   }
}

// ---------------------------------------------------------------------------
// SNAPSHOT - the immutable blob the engine pushes at Open. Internal plumbing:
// the engine synthesizes a JSON document of fixed-shape sections, copies it into
// guest memory via the Alloc handshake, and hands the generated Open its
// (offset, size). Snapshot_Load parses it once into the private SNAPSHOT_STORE
// before user code runs. A module never sees this type; it reads the parsed
// data through the typed HOST views (Location/Resource/Signature/Agent/
// Container). The raw bytes are valid only for the duration of the generated
// Open - the engine frees the guest block as soon as Open returns.
// ---------------------------------------------------------------------------

#[doc(hidden)]
#[derive(Copy, Clone)]
pub struct SNAPSHOT
{
   m_nOffset: u32,
   m_nLength: u32,
}

impl SNAPSHOT
{
   pub fn From_Raw (nOffset: i32, nSize: i32) -> Self
   {
      SNAPSHOT { m_nOffset: nOffset as u32, m_nLength: nSize as u32 }
   }

   pub (crate) fn Bytes (&self) -> &[u8]
   {
      if self.m_nLength == 0
      {
         &[]
      }
      else
      {
         unsafe { core::slice::from_raw_parts (self.m_nOffset as *const u8, self.m_nLength as usize) }
      }
   }

   pub (crate) fn Text (&self) -> &str
   {
      core::str::from_utf8 (self.Bytes ()).unwrap_or ("")
   }

   pub (crate) fn Parse (&self) -> SNAPSHOT_DATA
   {
      SNAPSHOT_DATA::deserialize_json (self.Text ()).unwrap_or_default ()
   }
}

// ---------------------------------------------------------------------------
// INSTANCE - the lifecycle a guest wasm instance implements. Wire it up with
// instance!. (The engine calls the running module a WASM_INSTANCE; a declared
// module in the manifest is the separate MODULE record.) Open receives a &HOST
// (persistent for the fabric's lifetime); the Open snapshot is parsed privately
// and read through the host's typed views.
// ---------------------------------------------------------------------------

pub trait INSTANCE
{
   fn Init () {}
   fn Open (pHost: &HOST) { let _ = pHost; }
   fn Close (pHost: &HOST) { let _ = pHost; }
   fn Shutdown () {}

   /// A timer armed via `HOST::Timer` fired. `twTimerIx` is the id returned by
   /// Set/Interval; `qwParam` is the cookie passed when arming. Default: ignore.
   fn Timer (pHost: &HOST, twTimerIx: u64, qwParam: u64) { let _ = (pHost, twTimerIx, qwParam); }

   /// A request sent via `REQUEST::Send` finished. `bSuccess` distinguishes a
   /// completed exchange from a transport failure - it is NOT the HTTP status, so a
   /// 404 arrives with `bSuccess` true and `Status` 404. Read the response through
   /// `pRequest`, then `Close` it (the guest owns the handle). Default: ignore,
   /// which leaks the handle, so override it if you send requests.
   fn Request (pHost: &HOST, pRequest: REQUEST, bSuccess: bool) { let _ = (pHost, pRequest, bSuccess); }

   /// A socket opened via `NETWORK::Socket_Open` changed state. These are the
   /// browser's four WebSocket events: onopen, onmessage, onerror, onclose.
   /// `Socket_Received` says a message is waiting and how big it is; take it with
   /// `SOCKET::Recv`, or it stays queued. `Socket_Failed` is always followed by
   /// `Socket_Closed` with code 1006, because a failure means no closing
   /// handshake happened. Defaults: ignore.
   fn Socket_Opened (pHost: &HOST, pSocket: SOCKET) { let _ = (pHost, pSocket); }
   fn Socket_Received (pHost: &HOST, pSocket: SOCKET, bBinary: bool, nSize: i64) { let _ = (pHost, pSocket, bBinary, nSize); }
   fn Socket_Failed (pHost: &HOST, pSocket: SOCKET) { let _ = (pHost, pSocket); }
   fn Socket_Closed (pHost: &HOST, pSocket: SOCKET, nCode: i32, bClean: bool) { let _ = (pHost, pSocket, nCode, bClean); }

   /// A Socket.IO connection opened via `NETWORK::Io_Open` changed state.
   /// `Io_Received` is `onAny` (take with `IO::Recv_Event` then `Recv`).
   /// `Io_Acked` is the reply to one `Emit_*_Ex`; `qwParam` is the cookie from
   /// that emit, and `Recv_Ack` takes the payload. Defaults: ignore.
   fn Io_Opened (pHost: &HOST, pIo: IO) { let _ = (pHost, pIo); }
   fn Io_Received (pHost: &HOST, pIo: IO, bBinary: bool, nSize: i64) { let _ = (pHost, pIo, bBinary, nSize); }
   fn Io_Failed (pHost: &HOST, pIo: IO) { let _ = (pHost, pIo); }
   fn Io_Closed (pHost: &HOST, pIo: IO, nCode: i32, bClean: bool) { let _ = (pHost, pIo, nCode, bClean); }
   fn Io_Acked (pHost: &HOST, pIo: IO, qwParam: u64, nSize: i64) { let _ = (pHost, pIo, qwParam, nSize); }

   /// A click landed on a panel element that has an id. `sId` is that id.
   /// Default: ignore.
   fn Pointer (pHost: &HOST, sId: &str) { let _ = (pHost, sId); }
}

// ---------------------------------------------------------------------------
// Memory + event exports the host calls. module! re-exports these under the
// ABI names. Alloc/Free let the host place bytes into guest memory (the Open
// snapshot, and later event packets); Notify is the host -> guest event entry
// point (inert until node events land).
// ---------------------------------------------------------------------------

pub fn Alloc (nSize: i32) -> i32
{
   let mut nOffset = 0;

   if nSize > 0
   {
      let mut aByte: Vec<u8> = Vec::with_capacity (nSize as usize);
      let pByte = aByte.as_mut_ptr ();

      core::mem::forget (aByte);

      nOffset = pByte as u32 as i32;
   }

   nOffset
}

pub fn Free (nOffset: i32, nSize: i32)
{
   if nOffset != 0  &&  nSize > 0
   {
      unsafe
      {
         let _ = Vec::from_raw_parts (nOffset as u32 as *mut u8, 0, nSize as usize);
      }
   }
}

// ---------------------------------------------------------------------------
// HOST registry - one persistent HOST per fabric, keyed by fabric index. The
// generated Open acquires it (creating on first use); callbacks find it; the
// generated Close releases it. Boxed so each HOST keeps a stable address as
// fabrics come and go. Single-threaded wasm, so the static mut is sound. One
// WASM instance can serve several fabrics, so several HOSTs may be live at once.
// ---------------------------------------------------------------------------

static mut HOST_STORE: Vec<Box<HOST>> = Vec::new ();

#[doc(hidden)]
pub fn Host_Acquire (twFabricIx: u64) -> &'static HOST
{
   unsafe
   {
      let pStore = &mut *core::ptr::addr_of_mut! (HOST_STORE);
      let mut pResult: *const HOST = core::ptr::null ();

      for pHost in pStore.iter ()
      {
         if pHost.Index () == twFabricIx
         {
            pResult = pHost.as_ref () as *const HOST;
            break;
         }
      }

      if pResult.is_null ()
      {
         pStore.push (Box::new (HOST::New (twFabricIx)));
         pResult = pStore.last ().unwrap ().as_ref () as *const HOST;
      }

      &*pResult
   }
}

#[doc(hidden)]
pub fn Host_Find (twFabricIx: u64) -> Option<&'static HOST>
{
   unsafe
   {
      let pStore = &mut *core::ptr::addr_of_mut! (HOST_STORE);
      let mut pResult: Option<&'static HOST> = None;

      for pHost in pStore.iter ()
      {
         if pHost.Index () == twFabricIx
         {
            pResult = Some (&*(pHost.as_ref () as *const HOST));
            break;
         }
      }

      pResult
   }
}

#[doc(hidden)]
pub fn Host_Release (twFabricIx: u64)
{
   unsafe
   {
      let pStore = &mut *core::ptr::addr_of_mut! (HOST_STORE);
      let mut nIndex = usize::MAX;

      for (nIz, pHost) in pStore.iter ().enumerate ()
      {
         if pHost.Index () == twFabricIx
         {
            nIndex = nIz;
            break;
         }
      }

      if nIndex != usize::MAX
      {
         pStore.remove (nIndex);
      }
   }
}

// ---------------------------------------------------------------------------
// EVENT - a decoded host -> guest Notify packet. The generated Notify export
// runs Event_Parse and dispatches to the matching INSTANCE hook, so a module
// only ever sees typed events (never the raw packet). Unknown events are inert
// (forward-compatible: a new host event an old module has no hook for is
// silently dropped).
// ---------------------------------------------------------------------------

#[doc(hidden)]
pub enum EVENT
{
   Timer           { pHost: &'static HOST, twTimerIx: u64, qwParam: u64 },
   Request         { pHost: &'static HOST, pRequest: REQUEST, bSuccess: bool },
   Socket_Opened   { pHost: &'static HOST, pSocket: SOCKET },
   Socket_Received { pHost: &'static HOST, pSocket: SOCKET, bBinary: bool, nSize: i64 },
   Socket_Failed   { pHost: &'static HOST, pSocket: SOCKET },
   Socket_Closed   { pHost: &'static HOST, pSocket: SOCKET, nCode: i32, bClean: bool },
   Io_Opened       { pHost: &'static HOST, pIo: IO },
   Io_Received     { pHost: &'static HOST, pIo: IO, bBinary: bool, nSize: i64 },
   Io_Failed       { pHost: &'static HOST, pIo: IO },
   Io_Closed       { pHost: &'static HOST, pIo: IO, nCode: i32, bClean: bool },
   Io_Acked        { pHost: &'static HOST, pIo: IO, qwParam: u64, nSize: i64 },
   Pointer         { pHost: &'static HOST, sId: String },
   Unknown,
}

#[doc(hidden)]
pub fn Event_Parse (nOffset: i32, nSize: i32) -> EVENT
{
   let mut eEvent = EVENT::Unknown;

   // Header is 8 bytes (wType u16, wMethod u16, dwSize u32); payload follows.
   if nOffset != 0  &&  nSize >= 8
   {
      let aByte = unsafe { core::slice::from_raw_parts (nOffset as u32 as *const u8, nSize as usize) };

      let wType    = u16::from_le_bytes ([aByte[0], aByte[1]]);
      let wMethod  = u16::from_le_bytes ([aByte[2], aByte[3]]);
      let aPayload = &aByte[8..];

      if wType == abi::kSNEEZE_ABI_TYPE_TIMER  &&  wMethod == abi::kSNEEZE_ABI_METHOD_TIMER_FIRED  &&  aPayload.len () >= 24
      {
         let twFabricIx = u64::from_le_bytes (aPayload[ 0.. 8].try_into ().unwrap ());
         let twTimerIx  = u64::from_le_bytes (aPayload[ 8..16].try_into ().unwrap ());
         let qwParam    = u64::from_le_bytes (aPayload[16..24].try_into ().unwrap ());

         if let Some (pHost) = Host_Find (twFabricIx)
         {
            eEvent = EVENT::Timer { pHost, twTimerIx, qwParam };
         }
      }
      else if wType == abi::kSNEEZE_ABI_TYPE_NETWORK  &&  wMethod == abi::kSNEEZE_ABI_METHOD_NETWORK_REQUEST_COMPLETED  &&  aPayload.len () >= 32
      {
         let twFabricIx  = u64::from_le_bytes (aPayload[ 0.. 8].try_into ().unwrap ());
         let twRequestIx = u64::from_le_bytes (aPayload[ 8..16].try_into ().unwrap ());
         let bSuccess    = u64::from_le_bytes (aPayload[16..24].try_into ().unwrap ());

         if let Some (pHost) = Host_Find (twFabricIx)
         {
            eEvent = EVENT::Request { pHost, pRequest: REQUEST::New (twRequestIx), bSuccess: bSuccess != 0 };
         }
      }
      else if wType == abi::kSNEEZE_ABI_TYPE_NETWORK  &&  aPayload.len () >= 32
      {
         let twFabricIx = u64::from_le_bytes (aPayload[ 0.. 8].try_into ().unwrap ());
         let twSocketIx = u64::from_le_bytes (aPayload[ 8..16].try_into ().unwrap ());
         let qwA        = u64::from_le_bytes (aPayload[16..24].try_into ().unwrap ());
         let qwB        = u64::from_le_bytes (aPayload[24..32].try_into ().unwrap ());

         if let Some (pHost) = Host_Find (twFabricIx)
         {
            let pSocket = SOCKET::New (twSocketIx);
            let pIo     = IO::New (twSocketIx);

            eEvent = match wMethod
            {
               abi::kSNEEZE_ABI_METHOD_NETWORK_SOCKET_OPENED   => EVENT::Socket_Opened   { pHost, pSocket },
               abi::kSNEEZE_ABI_METHOD_NETWORK_SOCKET_RECEIVED => EVENT::Socket_Received { pHost, pSocket, bBinary: qwA != 0, nSize: qwB as i64 },
               abi::kSNEEZE_ABI_METHOD_NETWORK_SOCKET_FAILED   => EVENT::Socket_Failed   { pHost, pSocket },
               abi::kSNEEZE_ABI_METHOD_NETWORK_SOCKET_CLOSED   => EVENT::Socket_Closed   { pHost, pSocket, nCode: qwA as i32, bClean: qwB != 0 },
               abi::kSNEEZE_ABI_METHOD_NETWORK_IO_OPENED       => EVENT::Io_Opened       { pHost, pIo },
               abi::kSNEEZE_ABI_METHOD_NETWORK_IO_RECEIVED     => EVENT::Io_Received     { pHost, pIo, bBinary: qwA != 0, nSize: qwB as i64 },
               abi::kSNEEZE_ABI_METHOD_NETWORK_IO_FAILED       => EVENT::Io_Failed       { pHost, pIo },
               abi::kSNEEZE_ABI_METHOD_NETWORK_IO_CLOSED       => EVENT::Io_Closed       { pHost, pIo, nCode: qwA as i32, bClean: qwB != 0 },
               abi::kSNEEZE_ABI_METHOD_NETWORK_IO_ACKED        => EVENT::Io_Acked        { pHost, pIo, qwParam: qwA, nSize: qwB as i64 },
               _                                              => EVENT::Unknown,
            };
         }
      }
      else if wType == abi::kSNEEZE_ABI_TYPE_VIEWPORT  &&  wMethod == abi::kSNEEZE_ABI_METHOD_VIEWPORT_POINTER  &&  aPayload.len () >= 16
      {
         let twFabricIx = u64::from_le_bytes (aPayload[0..8].try_into ().unwrap ());
         let nLen       = u64::from_le_bytes (aPayload[8..16].try_into ().unwrap ()) as usize;
         let nEnd       = 16 + nLen;

         if nEnd <= aPayload.len ()
         {
            if let Some (pHost) = Host_Find (twFabricIx)
            {
               if let Ok (sId) = String::from_utf8 (aPayload[16..nEnd].to_vec ())
               {
                  eEvent = EVENT::Pointer { pHost, sId };
               }
            }
         }
      }
   }

   eEvent
}

// ---------------------------------------------------------------------------
// instance! - generates the exports the engine looks up, delegating the
// lifecycle to a type that implements INSTANCE.
// ---------------------------------------------------------------------------

#[macro_export]
macro_rules! instance
{
   ($instance:ty) =>
   {
      #[no_mangle]
      pub extern "C" fn Init ()
      {
         <$instance as $crate::INSTANCE>::Init ();
      }

      #[no_mangle]
      pub extern "C" fn Open (twFabricIx: u64, nOffset: i32, nSize: i32)
      {
         $crate::Snapshot_Load ($crate::SNAPSHOT::From_Raw (nOffset, nSize));
         <$instance as $crate::INSTANCE>::Open ($crate::Host_Acquire (twFabricIx));
      }

      #[no_mangle]
      pub extern "C" fn Close (twFabricIx: u64)
      {
         if let Some (pHost) = $crate::Host_Find (twFabricIx)
         {
            <$instance as $crate::INSTANCE>::Close (pHost);
         }

         $crate::Host_Release (twFabricIx);
      }

      #[no_mangle]
      pub extern "C" fn Shutdown ()
      {
         <$instance as $crate::INSTANCE>::Shutdown ();
      }

      #[no_mangle]
      pub extern "C" fn Alloc (nSize: i32) -> i32
      {
         $crate::Alloc (nSize)
      }

      #[no_mangle]
      pub extern "C" fn Free (nOffset: i32, nSize: i32)
      {
         $crate::Free (nOffset, nSize);
      }

      #[no_mangle]
      pub extern "C" fn Notify (nOffset: i32, nSize: i32) -> i64
      {
         match $crate::Event_Parse (nOffset, nSize)
         {
            $crate::EVENT::Timer { pHost, twTimerIx, qwParam } =>
               <$instance as $crate::INSTANCE>::Timer (pHost, twTimerIx, qwParam),

            $crate::EVENT::Request { pHost, pRequest, bSuccess } =>
               <$instance as $crate::INSTANCE>::Request (pHost, pRequest, bSuccess),

            $crate::EVENT::Socket_Opened { pHost, pSocket } =>
               <$instance as $crate::INSTANCE>::Socket_Opened (pHost, pSocket),

            $crate::EVENT::Socket_Received { pHost, pSocket, bBinary, nSize } =>
               <$instance as $crate::INSTANCE>::Socket_Received (pHost, pSocket, bBinary, nSize),

            $crate::EVENT::Socket_Failed { pHost, pSocket } =>
               <$instance as $crate::INSTANCE>::Socket_Failed (pHost, pSocket),

            $crate::EVENT::Socket_Closed { pHost, pSocket, nCode, bClean } =>
               <$instance as $crate::INSTANCE>::Socket_Closed (pHost, pSocket, nCode, bClean),

            $crate::EVENT::Io_Opened { pHost, pIo } =>
               <$instance as $crate::INSTANCE>::Io_Opened (pHost, pIo),

            $crate::EVENT::Io_Received { pHost, pIo, bBinary, nSize } =>
               <$instance as $crate::INSTANCE>::Io_Received (pHost, pIo, bBinary, nSize),

            $crate::EVENT::Io_Failed { pHost, pIo } =>
               <$instance as $crate::INSTANCE>::Io_Failed (pHost, pIo),

            $crate::EVENT::Io_Closed { pHost, pIo, nCode, bClean } =>
               <$instance as $crate::INSTANCE>::Io_Closed (pHost, pIo, nCode, bClean),

            $crate::EVENT::Io_Acked { pHost, pIo, qwParam, nSize } =>
               <$instance as $crate::INSTANCE>::Io_Acked (pHost, pIo, qwParam, nSize),

            $crate::EVENT::Pointer { pHost, sId } =>
               <$instance as $crate::INSTANCE>::Pointer (pHost, &sId),

            $crate::EVENT::Unknown => {},
         }

         0
      }
   };
}
