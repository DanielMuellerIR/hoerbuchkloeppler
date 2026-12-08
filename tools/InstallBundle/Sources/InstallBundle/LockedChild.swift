import Darwin
import Foundation

enum LockedChild {
    // Zugriff erfolgt ausschließlich auf der seriellen Signal-Queue.
    private final class SignalTarget: @unchecked Sendable {
        var pid: pid_t?
    }

    static func run(_ arguments: [String]) throws -> Int32 {
        guard let executable = arguments.first else { throw InstallError.invalidArguments }
        let queue = DispatchQueue(label: "de.hoerbuchkloeppler.install.signals")
        let target = SignalTarget()
        let signals = [SIGINT, SIGTERM, SIGHUP, SIGQUIT]
        var sources: [DispatchSourceSignal] = []
        defer { sources.forEach { $0.cancel() } }
        let child = try queue.sync {
            for signal in signals {
                let source = DispatchSource.makeSignalSource(signal: signal, queue: queue)
                source.setEventHandler {
                    if let pid = target.pid { _ = kill(-pid, signal) }
                }
                Darwin.signal(signal, SIG_IGN)
                source.resume()
                sources.append(source)
            }
            let pid = try spawn(executable: executable, arguments: arguments, resetSignals: signals)
            target.pid = pid
            return pid
        }

        // Erst nach dem Deaktivieren der Weiterleitung die PID freigeben.
        // Bis dahin darf das System die Prozessgruppen-ID nicht wiederverwenden.
        var info = siginfo_t()
        while waitid(P_PID, id_t(child), &info, WEXITED | WNOWAIT) != 0 {
            let code = errno
            if code != EINTR { throw InstallError.posix("waitid", code) }
        }
        queue.sync { target.pid = nil }
        var status: Int32 = 0
        while waitpid(child, &status, 0) < 0 {
            let code = errno
            if code != EINTR { throw InstallError.posix("waitpid", code) }
        }
        return info.si_code == CLD_EXITED ? info.si_status : 128 + info.si_status
    }

    private static func spawn(executable: String, arguments: [String], resetSignals: [Int32]) throws -> pid_t {
        var attributes: posix_spawnattr_t?
        try check(posix_spawnattr_init(&attributes), operation: "posix_spawnattr_init")
        defer { posix_spawnattr_destroy(&attributes) }
        var signalSet = sigset_t()
        sigemptyset(&signalSet)
        for signal in resetSignals { sigaddset(&signalSet, signal) }
        try check(posix_spawnattr_setsigdefault(&attributes, &signalSet), operation: "posix_spawnattr_setsigdefault")
        try check(posix_spawnattr_setpgroup(&attributes, 0), operation: "posix_spawnattr_setpgroup")
        try check(posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_SETPGROUP | POSIX_SPAWN_SETSIGDEF)),
                  operation: "posix_spawnattr_setflags")

        var argv = arguments.map { strdup($0) }
        defer { argv.forEach { free($0) } }
        guard argv.allSatisfy({ $0 != nil }) else { throw InstallError.posix(executable, ENOMEM) }
        argv.append(nil)
        var envp = ProcessInfo.processInfo.environment.map { strdup("\($0.key)=\($0.value)") }
        defer { envp.forEach { free($0) } }
        guard envp.allSatisfy({ $0 != nil }) else { throw InstallError.posix(executable, ENOMEM) }
        envp.append(nil)
        var child: pid_t = 0
        try check(posix_spawn(&child, executable, nil, &attributes, &argv, &envp),
                  operation: executable)
        return child
    }

    private static func check(_ code: Int32, operation: String) throws {
        guard code == 0 else { throw InstallError.posix(operation, code) }
    }
}
