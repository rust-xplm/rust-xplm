// Licensed under either of:
/*
 * Apache License, Version 2.0:
 *
 * Copyright 2026 Sašo Kiselkov
 *
 * Licensed under the Apache License, Version 2.0 (the "License");
 * you may not use this file except in compliance with the License.
 * You may obtain a copy of the License at
 *
 *      http://www.apache.org/licenses/LICENSE-2.0
 *
 * Unless required by applicable law or agreed to in writing, software
 * distributed under the License is distributed on an "AS IS" BASIS,
 * WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
 * See the License for the specific language governing permissions and
 * limitations under the License.
 */
/*
 * MIT license:
 *
 * Copyright (c) 2026 Sašo Kiselkov
 *
 * Permission is hereby granted, free of charge, to any person obtaining a
 * copy of this software and associated documentation files (the "Software"),
 * to deal in the Software without restriction, including without limitation
 * the rights to use, copy, modify, merge, publish, distribute, sublicense,
 * and/or sell copies of the Software, and to permit persons to whom the
 * Software is furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this public notice shall be included in
 * all copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
 * FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
 * DEALINGS IN THE SOFTWARE.
 */

use std::{
    borrow::Cow,
    ffi::{c_char, CStr},
};

/// Text from a string that X-Plane documents as present. A null pointer logs a line and answers
/// empty text, so the callback still runs.
///
/// Decoding is lossy rather than an error, because throwing away the whole callback is worse than
/// a mangled URL or JSON payload.
///
/// # Safety
///
/// `pointer` must be null or a valid NUL-terminated C string that outlives the returned
/// borrow, which is how every X-Plane string argument works.
pub(crate) unsafe fn text_or_empty<'a>(
    kind: &'static str,
    hook: &str,
    pointer: *const c_char,
) -> Cow<'a, str> {
    if pointer.is_null() {
        crate::debugln!("[{kind}] {hook} callback arrived with a null string");
        return Cow::Borrowed("");
    }
    unsafe { CStr::from_ptr(pointer) }.to_string_lossy()
}

/// An optional string: for these callbacks a null pointer is X-Plane's way of saying there
/// is no value, which becomes `None` rather than an empty string.
///
/// # Safety
///
/// As [`text_or_empty`].
pub(crate) unsafe fn optional_text<'a>(pointer: *const c_char) -> Option<Cow<'a, str>> {
    if pointer.is_null() {
        return None;
    }
    Some(unsafe { CStr::from_ptr(pointer) }.to_string_lossy())
}
