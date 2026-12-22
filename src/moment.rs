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

//! `MOMENT` - the 80-byte guest-resident instant produced by `CHRONO`.
//!
//! Like `SNEEZE_ABI_MAPOBJECT` this is a raw wire struct, but it flows host ->
//! guest: the guest hands the host a `MOMENT` by (offset, length) and the host
//! fills it in one call - the instant on all four scales (`ut`, `wt`, `tt`,
//! `mt`) plus its UTC, local and MTC calendar breakdowns - so every getter
//! reads a cached field with no host crossing. Setters re-cross (the host owns
//! every calendar) and rewrite the struct in place, matching JavaScript
//! `Date`'s mutable semantics.
//!
//! UTC, LOCAL and MTC are zones: ways to display an instant. `mt` is how an
//! instant is stored. A civil fraction is in 100 ns; `Milli` and `Tick`
//! (1/64 s) are views of it. An MTC fraction is the hundredth. A zeroed
//! `MOMENT` (`cvtUtc.bMonth == 0`) is the invalid sentinel.

use crate::abi::*;
use crate::abi::eSNEEZE_ABI_CHRONO_ZONE::{kSNEEZE_ABI_CHRONO_ZONE_UTC, kSNEEZE_ABI_CHRONO_ZONE_LOCAL, kSNEEZE_ABI_CHRONO_ZONE_MTC};
use crate::abi::eSNEEZE_ABI_CHRONO_SCALE::{kSNEEZE_ABI_CHRONO_SCALE_UT, kSNEEZE_ABI_CHRONO_SCALE_WT, kSNEEZE_ABI_CHRONO_SCALE_TT, kSNEEZE_ABI_CHRONO_SCALE_MT};
use crate::ffi::PACKET;

// 100 ns units per civil sub-second grain. 1/64 s and 1 ms both divide 100 ns
// evenly (but not each other), so dwFraction holds both exactly.
const HNS_PER_TICK: u32 = 156250;   // 1/64 s
const HNS_PER_MS:   u32 = 10000;    // 1 ms

// One calendar breakdown (SNEEZE_ABI_CALENDARTIME). Its natural C layout has
// the same offsets as the packed wire struct.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct SNEEZE_ABI_CALENDARTIME
{
   nYear:      i32,   // civil: astronomical year; MTC: metaversal year
   bMonth:     u8,    // civil 1-12, 0 = invalid; MTC 0-9
   bDay:       u8,    // civil 1-31; MTC 0-9
   bHour:      u8,    // civil 0-23; MTC 0-99
   bMinute:    u8,    // civil 0-59; MTC 0-99
   bSecond:    u8,    // civil 0-59; MTC 0-99
   bWeekday:   u8,    // civil 0-6 (0 = Sunday); MTC 0
   nZone:      i16,   // civil: minutes east of UTC; MTC 0
   dwFraction: u32,   // civil: 100 ns (0..9,999,999); MTC: hundredth (0-99)
}

#[repr(C)]
#[derive(Copy, Clone)]
pub struct MOMENT
{
   ut:       i64,                       // ms since 1970-01-01, UTC
   wt:       i64,                       // 1/64 s since 1601-01-01, UTC
   tt:       i64,                       // 1/64 s of TT since J2000.0
   mt:       i64,                       // 1/100 metaversal second since J2000.0
   cvtUtc:   SNEEZE_ABI_CALENDARTIME,   // UTC
   cvtLocal: SNEEZE_ABI_CALENDARTIME,   // the local offset (cvtLocal.nZone)
   mvtMtc:   SNEEZE_ABI_CALENDARTIME,   // MTC
}

const _: () = assert! (core::mem::size_of::<SNEEZE_ABI_CALENDARTIME> () == 16);
const _: () = assert! (core::mem::size_of::<MOMENT> () == 80);

impl MOMENT
{
   pub const SIZE: usize = 80;

   // --- Construction. A fresh MOMENT is the zeroed invalid sentinel until a
   //     host fill stamps it. The reserved twFabricIx in every CHRONO call is 0:
   //     clocks and calendars are global, so a MOMENT needs no fabric. ---

   pub fn Null () -> Self { unsafe { core::mem::zeroed () } }

   /// Fills from a `ut` (ms since 1970, UTC).
   pub fn From_Ut (ut: i64) -> Self { let mut Moment = Self::Null (); Moment.Scale_Set (kSNEEZE_ABI_CHRONO_SCALE_UT, ut); Moment }

   /// Fills from a `wt` (1/64 s since 1601, UTC).
   pub fn From_Wt (wt: i64) -> Self { let mut Moment = Self::Null (); Moment.Scale_Set (kSNEEZE_ABI_CHRONO_SCALE_WT, wt); Moment }

   /// Fills from a `tt` (1/64 s of TT since J2000.0).
   pub fn From_Tt (tt: i64) -> Self { let mut Moment = Self::Null (); Moment.Scale_Set (kSNEEZE_ABI_CHRONO_SCALE_TT, tt); Moment }

   /// Fills from an `mt` (1/100 metaversal second since J2000.0).
   pub fn From_Mt (mt: i64) -> Self { let mut Moment = Self::Null (); Moment.Scale_Set (kSNEEZE_ABI_CHRONO_SCALE_MT, mt); Moment }

   /// Builds from calendar fields in the given zone. Fields roll over (month
   /// 13 is January of the next year). The fraction is zero.
   pub fn From_Parts (nYear: i32, nMonth: i32, nDay: i32, nHour: i32, nMinute: i32, nSecond: i32, eZone: eSNEEZE_ABI_CHRONO_ZONE) -> Self
   {      let mut Moment = Self::Null ();
      Moment.Calendar_Set (eZone, nYear, nMonth, nDay, nHour, nMinute, nSecond, 0);      Moment   }

   /// Parses ISO-8601 in UTC or LOCAL (a trailing `Z` forces UTC) or the mt
   /// text in MTC (`25.5.1 00:78:80.00`).
   pub fn Parse (sText: &str, eZone: eSNEEZE_ABI_CHRONO_ZONE) -> Self
   {      let mut Moment = Self::Null ();

      let mut pPacket = PACKET::New (kSNEEZE_ABI_TYPE_CHRONO, kSNEEZE_ABI_METHOD_CHRONO_PARSE);

      pPacket.Write_Qword  (0);
      pPacket.Write_Number (eZone as i32);
      pPacket.Write_Text   (sText);
      pPacket.Write_Bytes  (Moment.Pointer_Mut (), MOMENT::SIZE);

      pPacket.Send ();
      Moment   }

   // Crate-internal fills for the CHRONO / PERFORMANCE facades.

   pub (crate) fn From_Now (twFabricIx: u64) -> Self
   {      let mut Moment = Self::Null ();

      let mut pPacket = PACKET::New (kSNEEZE_ABI_TYPE_CHRONO, kSNEEZE_ABI_METHOD_CHRONO_NOW);

      pPacket.Write_Qword (twFabricIx);
      pPacket.Write_Bytes (Moment.Pointer_Mut (), MOMENT::SIZE);

      pPacket.Send ();
      Moment   }

   pub (crate) fn From_Origin (twFabricIx: u64) -> Self
   {      let mut Moment = Self::Null ();

      let mut pPacket = PACKET::New (kSNEEZE_ABI_TYPE_PERFORMANCE, kSNEEZE_ABI_METHOD_PERFORMANCE_ORIGIN);

      pPacket.Write_Qword (twFabricIx);
      pPacket.Write_Bytes (Moment.Pointer_Mut (), MOMENT::SIZE);

      pPacket.Send ();
      Moment   }

   // --- Validity and the four scales ---

   pub fn IsValid (&self) -> bool { self.cvtUtc.bMonth != 0 }

   pub fn Ut   (&self) -> i64 { self.ut }
   pub fn Wt   (&self) -> i64 { self.wt }
   pub fn Tt   (&self) -> i64 { self.tt }
   pub fn Mt   (&self) -> i64 { self.mt }

   /// The local offset from UTC, in minutes east.
   pub fn Zone (&self) -> i32 { self.cvtLocal.nZone as i32 }

   // --- Local calendar (JS Date's getFullYear/getMonth/... family) ---

   pub fn Year    (&self) -> i32 {  self.cvtLocal.nYear }
   pub fn Month   (&self) -> i32 {  self.cvtLocal.bMonth as i32 }
   pub fn Day     (&self) -> i32 {  self.cvtLocal.bDay as i32 }
   pub fn Weekday (&self) -> i32 {  self.cvtLocal.bWeekday as i32 }
   pub fn Hour    (&self) -> i32 {  self.cvtLocal.bHour as i32 }
   pub fn Minute  (&self) -> i32 {  self.cvtLocal.bMinute as i32 }
   pub fn Second  (&self) -> i32 {  self.cvtLocal.bSecond as i32 }
   pub fn Milli   (&self) -> i32 { (self.cvtLocal.dwFraction / HNS_PER_MS)   as i32 }
   pub fn Tick    (&self) -> i32 { (self.cvtLocal.dwFraction / HNS_PER_TICK) as i32 }

   // --- UTC calendar (JS Date's getUTCFullYear/... family) ---

   pub fn Year_Utc    (&self) -> i32 {  self.cvtUtc.nYear }
   pub fn Month_Utc   (&self) -> i32 {  self.cvtUtc.bMonth as i32 }
   pub fn Day_Utc     (&self) -> i32 {  self.cvtUtc.bDay as i32 }
   pub fn Weekday_Utc (&self) -> i32 {  self.cvtUtc.bWeekday as i32 }
   pub fn Hour_Utc    (&self) -> i32 {  self.cvtUtc.bHour as i32 }
   pub fn Minute_Utc  (&self) -> i32 {  self.cvtUtc.bMinute as i32 }
   pub fn Second_Utc  (&self) -> i32 {  self.cvtUtc.bSecond as i32 }
   pub fn Milli_Utc   (&self) -> i32 { (self.cvtUtc.dwFraction / HNS_PER_MS)   as i32 }
   pub fn Tick_Utc    (&self) -> i32 { (self.cvtUtc.dwFraction / HNS_PER_TICK) as i32 }

   // --- MTC calendar (the digits of mt) ---

   pub fn Year_Mtc      (&self) -> i32 { self.mvtMtc.nYear }
   pub fn Month_Mtc     (&self) -> i32 { self.mvtMtc.bMonth as i32 }
   pub fn Day_Mtc       (&self) -> i32 { self.mvtMtc.bDay as i32 }
   pub fn Hour_Mtc      (&self) -> i32 { self.mvtMtc.bHour as i32 }
   pub fn Minute_Mtc    (&self) -> i32 { self.mvtMtc.bMinute as i32 }
   pub fn Second_Mtc    (&self) -> i32 { self.mvtMtc.bSecond as i32 }
   pub fn Hundredth_Mtc (&self) -> i32 { self.mvtMtc.dwFraction as i32 }

   // --- Local mutators. Each substitutes one field into the cached local
   //     breakdown and re-sends the whole set; the host renormalizes and
   //     rewrites the MOMENT in place (JS Date set* semantics). ---

   pub fn Year_Set   (&mut self, nYear: i32)   { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_LOCAL, self.cvtLocal, Some (nYear), None, None, None, None, None, None); }
   pub fn Month_Set  (&mut self, nMonth: i32)  { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_LOCAL, self.cvtLocal, None, Some (nMonth), None, None, None, None, None); }
   pub fn Day_Set    (&mut self, nDay: i32)    { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_LOCAL, self.cvtLocal, None, None, Some (nDay), None, None, None, None); }
   pub fn Hour_Set   (&mut self, nHour: i32)   { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_LOCAL, self.cvtLocal, None, None, None, Some (nHour), None, None, None); }
   pub fn Minute_Set (&mut self, nMinute: i32) { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_LOCAL, self.cvtLocal, None, None, None, None, Some (nMinute), None, None); }
   pub fn Second_Set (&mut self, nSecond: i32) { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_LOCAL, self.cvtLocal, None, None, None, None, None, Some (nSecond), None); }
   pub fn Milli_Set  (&mut self, nMilli: i32)  { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_LOCAL, self.cvtLocal, None, None, None, None, None, None, Some (nMilli * HNS_PER_MS as i32)); }
   pub fn Tick_Set   (&mut self, nTick: i32)   { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_LOCAL, self.cvtLocal, None, None, None, None, None, None, Some (nTick * HNS_PER_TICK as i32)); }

   // --- UTC mutators (JS Date setUTC* family) ---

   pub fn Year_Utc_Set   (&mut self, nYear: i32)   { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_UTC, self.cvtUtc, Some (nYear), None, None, None, None, None, None); }
   pub fn Month_Utc_Set  (&mut self, nMonth: i32)  { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_UTC, self.cvtUtc, None, Some (nMonth), None, None, None, None, None); }
   pub fn Day_Utc_Set    (&mut self, nDay: i32)    { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_UTC, self.cvtUtc, None, None, Some (nDay), None, None, None, None); }
   pub fn Hour_Utc_Set   (&mut self, nHour: i32)   { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_UTC, self.cvtUtc, None, None, None, Some (nHour), None, None, None); }
   pub fn Minute_Utc_Set (&mut self, nMinute: i32) { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_UTC, self.cvtUtc, None, None, None, None, Some (nMinute), None, None); }
   pub fn Second_Utc_Set (&mut self, nSecond: i32) { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_UTC, self.cvtUtc, None, None, None, None, None, Some (nSecond), None); }
   pub fn Milli_Utc_Set  (&mut self, nMilli: i32)  { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_UTC, self.cvtUtc, None, None, None, None, None, None, Some (nMilli * HNS_PER_MS as i32)); }
   pub fn Tick_Utc_Set   (&mut self, nTick: i32)   { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_UTC, self.cvtUtc, None, None, None, None, None, None, Some (nTick * HNS_PER_TICK as i32)); }

   // --- MTC mutators. A field may run past its digit (minute 120 is the next
   //     hour and 20 minutes). ---

   pub fn Year_Mtc_Set      (&mut self, nYear: i32)      { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_MTC, self.mvtMtc, Some (nYear), None, None, None, None, None, None); }
   pub fn Month_Mtc_Set     (&mut self, nMonth: i32)     { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_MTC, self.mvtMtc, None, Some (nMonth), None, None, None, None, None); }
   pub fn Day_Mtc_Set       (&mut self, nDay: i32)       { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_MTC, self.mvtMtc, None, None, Some (nDay), None, None, None, None); }
   pub fn Hour_Mtc_Set      (&mut self, nHour: i32)      { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_MTC, self.mvtMtc, None, None, None, Some (nHour), None, None, None); }
   pub fn Minute_Mtc_Set    (&mut self, nMinute: i32)    { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_MTC, self.mvtMtc, None, None, None, None, Some (nMinute), None, None); }
   pub fn Second_Mtc_Set    (&mut self, nSecond: i32)    { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_MTC, self.mvtMtc, None, None, None, None, None, Some (nSecond), None); }
   pub fn Hundredth_Mtc_Set (&mut self, nHundredth: i32) { self.Field_Set (kSNEEZE_ABI_CHRONO_ZONE_MTC, self.mvtMtc, None, None, None, None, None, None, Some (nHundredth)); }

   // --- The whole instant from one scale (JS Date's setTime) ---

   pub fn Ut_Set (&mut self, ut: i64) { self.Scale_Set (kSNEEZE_ABI_CHRONO_SCALE_UT, ut); }
   pub fn Wt_Set (&mut self, wt: i64) { self.Scale_Set (kSNEEZE_ABI_CHRONO_SCALE_WT, wt); }
   pub fn Tt_Set (&mut self, tt: i64) { self.Scale_Set (kSNEEZE_ABI_CHRONO_SCALE_TT, tt); }
   pub fn Mt_Set (&mut self, mt: i64) { self.Scale_Set (kSNEEZE_ABI_CHRONO_SCALE_MT, mt); }

   // --- Formatting ---

   /// ISO-8601 UTC (`YYYY-MM-DDTHH:MM:SS.mmmZ`), built guest-side from the
   /// cached UTC breakdown - no host crossing (JS toISOString).
   pub fn String_Iso (&self) -> String
   {
      let Calendar = self.cvtUtc;
      let nMs      = Calendar.dwFraction / HNS_PER_MS;

      format! ("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z", Calendar.nYear, Calendar.bMonth, Calendar.bDay, Calendar.bHour, Calendar.bMinute, Calendar.bSecond, nMs)
   }

   /// JSON serialization: the ISO-8601 UTC string (JS toJSON).
   pub fn Json (&self) -> String { self.String_Iso () }

   /// Renders via the host's formatter. An empty `sSpec` yields the default
   /// form for the zone; a civil spec uses strftime fields; MTC takes no spec.
   pub fn Format (&self, eZone: eSNEEZE_ABI_CHRONO_ZONE, sSpec: &str) -> String
   {
      let mut sResult = String::new ();
      let mut aByte   = vec![0u8; 64];
      let nProbe      = self.Format_Into (eZone, sSpec, &mut aByte);

      if nProbe > 0
      {
         let mut nNeeded = nProbe as usize;
         let mut bValid  = true;

         if nNeeded > aByte.len ()
         {
            aByte = vec![0u8; nNeeded];
            let nAgain = self.Format_Into (eZone, sSpec, &mut aByte);

            if nAgain > 0 { nNeeded = nAgain as usize; }
            else          { bValid  = false; }
         }

         if bValid
         {
            let nCount = if nNeeded < aByte.len () { nNeeded } else { aByte.len () };

            aByte.truncate (nCount);
            sResult = String::from_utf8 (aByte).unwrap_or_default ();
         }
      }

      sResult
   }

   /// Local default rendering (JS toString).
   pub fn String     (&self) -> String { self.Format (kSNEEZE_ABI_CHRONO_ZONE_LOCAL, "") }

   /// UTC default rendering (JS toUTCString).
   pub fn String_Utc (&self) -> String { self.Format (kSNEEZE_ABI_CHRONO_ZONE_UTC, "") }

   /// MTC rendering, the mt text (`25.5.1 00:78:80.00`).
   pub fn String_Mtc (&self) -> String { self.Format (kSNEEZE_ABI_CHRONO_ZONE_MTC, "") }

   // --- Wire access ---

   pub (crate) fn Pointer (&self) -> *const u8 { self as *const MOMENT as *const u8 }

   // -----------------------------------------------------------------------
   // Internals.
   // -----------------------------------------------------------------------

   // Provenance for the host's write must come from &mut, not &self.
   fn Pointer_Mut (&mut self) -> *const u8 { self as *mut MOMENT as *const u8 }

   fn Scale_Set (&mut self, eScale: eSNEEZE_ABI_CHRONO_SCALE, nTime: i64)
   {
      let mut pPacket = PACKET::New (kSNEEZE_ABI_TYPE_CHRONO, kSNEEZE_ABI_METHOD_CHRONO_MOMENT);

      pPacket.Write_Qword  (0);
      pPacket.Write_Number (eScale as i32);
      pPacket.Write_Qword  (nTime as u64);
      pPacket.Write_Bytes  (self.Pointer_Mut (), MOMENT::SIZE);

      pPacket.Send ();
   }

   // Re-sends a cached breakdown with any given fields substituted.
   fn Field_Set (&mut self, eZone: eSNEEZE_ABI_CHRONO_ZONE, Calendar: SNEEZE_ABI_CALENDARTIME, nYear: Option<i32>, nMonth: Option<i32>, nDay: Option<i32>, nHour: Option<i32>, nMinute: Option<i32>, nSecond: Option<i32>, nFraction: Option<i32>)
   {
      self.Calendar_Set (eZone, nYear.unwrap_or (Calendar.nYear), nMonth.unwrap_or (Calendar.bMonth as i32), nDay.unwrap_or (Calendar.bDay as i32), nHour.unwrap_or (Calendar.bHour as i32), nMinute.unwrap_or (Calendar.bMinute as i32), nSecond.unwrap_or (Calendar.bSecond as i32), nFraction.unwrap_or (Calendar.dwFraction as i32));
   }

   fn Calendar_Set (&mut self, eZone: eSNEEZE_ABI_CHRONO_ZONE, nYear: i32, nMonth: i32, nDay: i32, nHour: i32, nMinute: i32, nSecond: i32, nFraction: i32)
   {
      let mut pPacket = PACKET::New (kSNEEZE_ABI_TYPE_CHRONO, kSNEEZE_ABI_METHOD_CHRONO_SET);

      pPacket.Write_Qword  (0);
      pPacket.Write_Number (eZone as i32);
      pPacket.Write_Number (nYear);
      pPacket.Write_Number (nMonth);
      pPacket.Write_Number (nDay);
      pPacket.Write_Number (nHour);
      pPacket.Write_Number (nMinute);
      pPacket.Write_Number (nSecond);
      pPacket.Write_Number (nFraction);
      pPacket.Write_Bytes  (self.Pointer_Mut (), MOMENT::SIZE);

      pPacket.Send ();
   }

   fn Format_Into (&self, eZone: eSNEEZE_ABI_CHRONO_ZONE, sSpec: &str, aByte: &mut [u8]) -> i64
   {
      let mut pPacket = PACKET::New (kSNEEZE_ABI_TYPE_CHRONO, kSNEEZE_ABI_METHOD_CHRONO_FORMAT);

      pPacket.Write_Qword  (0);
      pPacket.Write_Number (eZone as i32);
      pPacket.Write_Text   (sSpec);
      pPacket.Write_Bytes  (self.Pointer (), MOMENT::SIZE);
      pPacket.Write_Bytes  (aByte.as_ptr (), aByte.len ());

      pPacket.Send ()
   }
}
