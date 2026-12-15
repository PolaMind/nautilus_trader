// -------------------------------------------------------------------------------------------------
//  Copyright (C) 2015-2026 Nautech Systems Pty Ltd. All rights reserved.
//  https://nautechsystems.io
//
//  Licensed under the GNU Lesser General Public License Version 3.0 (the "License");
//  You may not use this file except in compliance with the License.
//  You may obtain a copy of the License at https://www.gnu.org/licenses/lgpl-3.0.en.html
//
//  Unless required by applicable law or agreed to in writing, software
//  distributed under the License is distributed on an "AS IS" BASIS,
//  WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
//  See the License for the specific language governing permissions and
//  limitations under the License.
// -------------------------------------------------------------------------------------------------

//! Process isolation for tests which install a process-global logger.

/// Re-run exactly one libtest case in a fresh process. Returns true in the
/// parent after a successful child test, false in the child so the caller
/// executes its original assertions. The marker is scoped to the exact test
/// name; it never changes the parent process environment or logger.
pub(crate) fn isolate_global_logger_test(qualified_name: &str) -> bool {
    const CHILD_TEST: &str = "NAUTILUS_HYPERLIQUID_ISOLATED_LOGGER_TEST";
    // module_path! includes the crate name, whereas libtest names do not.
    let (_, test_name) = qualified_name
        .split_once("::")
        .expect("expected crate-qualified libtest name");
    if std::env::var(CHILD_TEST).as_deref() == Ok(test_name) {
        return false;
    }

    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test_name, "--test-threads=1", "--nocapture"])
        .env(CHILD_TEST, test_name)
        .output()
        .expect("failed to run isolated logger test");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    // A misspelled --exact filter exits successfully with zero tests.
    assert!(
        output.status.success() && stdout.contains("test result: ok. 1 passed;"),
        "isolated logger test {test_name} failed ({:?})\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status,
    );
    true
}
