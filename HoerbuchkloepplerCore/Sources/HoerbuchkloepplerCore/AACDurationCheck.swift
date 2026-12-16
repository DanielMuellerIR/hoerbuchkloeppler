import AudioToolbox
import Foundation

enum AACDurationCheck {
    static let wrapFrames = Double(UInt32.max) + 1

    static func hasLikelyOverflow(at url: URL, reportedSeconds: Double) -> Bool {
        guard reportedSeconds.isFinite, reportedSeconds > 0 else { return false }

        var file: AudioFileID?
        guard AudioFileOpenURL(url as CFURL, .readPermission, 0, &file) == noErr,
              let file else { return false }
        defer { AudioFileClose(file) }

        var format = AudioStreamBasicDescription()
        var formatSize = UInt32(MemoryLayout.size(ofValue: format))
        guard AudioFileGetProperty(file, kAudioFilePropertyDataFormat, &formatSize, &format) == noErr,
              [
                  kAudioFormatMPEG4AAC, kAudioFormatMPEG4AAC_HE, kAudioFormatMPEG4AAC_HE_V2,
                  kAudioFormatMPEG4AAC_LD, kAudioFormatMPEG4AAC_ELD, kAudioFormatMPEG4AAC_ELD_SBR,
                  kAudioFormatMPEG4AAC_ELD_V2, kAudioFormatMPEG4AAC_Spatial
              ].contains(format.mFormatID) else { return false }

        var packetCount: UInt64 = 0
        var packetCountSize = UInt32(MemoryLayout.size(ofValue: packetCount))
        guard AudioFileGetProperty(file, kAudioFilePropertyAudioDataPacketCount, &packetCountSize, &packetCount)
                == noErr else { return false }
        return hasLikelyOverflow(
            packetCount: packetCount,
            framesPerPacket: format.mFramesPerPacket,
            sampleRate: format.mSampleRate,
            reportedSeconds: reportedSeconds
        )
    }

    static func hasLikelyOverflow(
        packetCount: UInt64,
        framesPerPacket: UInt32,
        sampleRate: Double,
        reportedSeconds: Double
    ) -> Bool {
        guard packetCount > 0, framesPerPacket > 0,
              sampleRate.isFinite, sampleRate > 0,
              reportedSeconds.isFinite, reportedSeconds > 0 else { return false }

        let packetFrames = Double(packetCount) * Double(framesPerPacket)
        let reportedFrames = (reportedSeconds * sampleRate).rounded()
        guard reportedFrames.isFinite, reportedFrames < packetFrames, packetFrames.ulp <= 1 else { return false }

        // Die Paketanzahl bleibt beim Überlauf der 32-Bit-Dauer im MP4-Header erhalten.
        // Priming, Padding und Rundung dürfen den Abstand um bis zu vier Pakete verschieben.
        let difference = packetFrames - reportedFrames
        let wraps = (difference / wrapFrames).rounded()
        let tolerance = 4 * Double(framesPerPacket)
        return wraps >= 1 && abs(difference - wraps * wrapFrames) <= tolerance
    }
}
