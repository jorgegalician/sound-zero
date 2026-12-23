import Foundation

/// Installs/uninstalls `SoundZero.driver`, or all of Sound Zero, with administrator privileges, off
/// the Main thread.
///
/// The AppleScript is a fixed string: paths travel as `osascript` argv and reach the shell only
/// through `quoted form of`, so no path character (quote, backslash, `$`, newline) can change the
/// privileged command. Nothing is interpolated into AppleScript or shell source.
enum DriverInstaller {
    static let installedPath = "/Library/Audio/Plug-Ins/HAL/SoundZero.driver"

    static let script = """
        on run argv
            set dst to quoted form of (item 1 of argv)
            if (count of argv) > 1 then
                set src to quoted form of (item 2 of argv)
                do shell script "rm -rf " & dst & " && cp -R " & src & " " & dst & ¬
                    " && chown -R root:wheel " & dst & " && chmod -R a+rX " & dst & ¬
                    " && killall coreaudiod" with administrator privileges
            else
                do shell script "rm -rf " & dst & " && killall coreaudiod" ¬
                    with administrator privileges
            end if
        end run
        """

    /// Runs the privileged install (`bundledDriver != nil`) or uninstall. Returns `nil` on success,
    /// otherwise the error text (including the user cancelling the authorization prompt).
    static func run(bundledDriver: String?) async -> String? {
        await runOsascript(["-e", script, installedPath] + (bundledDriver.map { [$0] } ?? []))
    }

    /// Runs the app's bundled `uninstall.sh` (the same file as `tools/install/uninstall.sh`) as root. Same
    /// argv-only rule as `script`: `--purge` is a literal chosen by count, never passed through.
    static let uninstallScript = """
        on run argv
            set cmd to quoted form of (item 1 of argv) & " --no-quit --user-home " & ¬
                quoted form of (item 2 of argv)
            if (count of argv) > 2 then set cmd to cmd & " --purge"
            do shell script cmd with administrator privileges
        end run
        """

    /// Removes the app, the driver, the szctl link and the installer receipts; with `purge`, also
    /// `~/Library/Application Support/SoundZero`. Returns `nil` on success, else the error text.
    static func uninstallAll(bundledScript: String, userHome: String, purge: Bool) async -> String? {
        await runOsascript(["-e", uninstallScript, bundledScript, userHome] + (purge ? ["purge"] : []))
    }

    private static func runOsascript(_ args: [String]) async -> String? {
        await withCheckedContinuation { cont in
            DispatchQueue.global(qos: .userInitiated).async {
                let proc = Process()
                proc.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
                proc.arguments = args
                let stderr = Pipe()
                proc.standardError = stderr
                proc.standardOutput = FileHandle.nullDevice
                do {
                    try proc.run()
                } catch {
                    cont.resume(returning: error.localizedDescription)
                    return
                }
                let errData = stderr.fileHandleForReading.readDataToEndOfFile()
                proc.waitUntilExit()
                let message = String(decoding: errData, as: UTF8.self)
                    .trimmingCharacters(in: .whitespacesAndNewlines)
                cont.resume(returning: proc.terminationStatus == 0 ? nil : message)
            }
        }
    }
}
