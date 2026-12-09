import Foundation

/// Installs/uninstalls `SoundZero.driver` with administrator privileges, off the Main thread.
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
        let args = ["-e", script, installedPath] + (bundledDriver.map { [$0] } ?? [])
        return await withCheckedContinuation { cont in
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
