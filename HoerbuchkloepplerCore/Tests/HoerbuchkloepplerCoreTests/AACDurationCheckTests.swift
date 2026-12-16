import Testing
@testable import HoerbuchkloepplerCore

struct AACDurationCheckTests {
    @Test("Überlauf der Dauer bei 32 kHz")
    func overflowAt32kHz() {
        // Gemessene Paketanzahl und AVFoundation-Dauer der betroffenen Datei.
        #expect(AACDurationCheck.hasLikelyOverflow(
            packetCount: 4_221_055, framesPerPacket: 1_024, sampleRate: 32_000, reportedSeconds: 855.966
        ))
    }

    @Test("Überlauf der Dauer bei 44,1 kHz")
    func overflowAt44kHz() {
        #expect(AACDurationCheck.hasLikelyOverflow(
            packetCount: 4_319_304, framesPerPacket: 1_024, sampleRate: 44_100, reportedSeconds: 2_902.471
        ))
    }

    @Test("Mehrfacher Überlauf der Dauer")
    func repeatedOverflow() {
        #expect(AACDurationCheck.hasLikelyOverflow(
            packetCount: 8_420_000, framesPerPacket: 1_024, sampleRate: 32_000, reportedSeconds: 1_004.544
        ))
    }

    @Test("Korrekte 64-Bit-Dauer und gekürzte Wiedergabe", arguments: [135_073.694, 3_600.0, 900.0])
    func validDuration(reportedSeconds: Double) {
        #expect(!AACDurationCheck.hasLikelyOverflow(
            packetCount: 4_221_055, framesPerPacket: 1_024, sampleRate: 32_000, reportedSeconds: reportedSeconds
        ))
    }

    @Test("Abweichung um vier Pakete liegt gerade noch in der Toleranz")
    func toleranceBoundary() {
        #expect(AACDurationCheck.hasLikelyOverflow(
            packetCount: 4_221_055, framesPerPacket: 1_024, sampleRate: 32_000, reportedSeconds: 855.904
        ))
        #expect(!AACDurationCheck.hasLikelyOverflow(
            packetCount: 4_221_055, framesPerPacket: 1_024, sampleRate: 32_000, reportedSeconds: 855.90396875
        ))
    }

    @Test("Ungültige gemeldete Dauer", arguments: [0.0, -1.0, Double.infinity, Double.nan])
    func invalidDuration(reportedSeconds: Double) {
        #expect(!AACDurationCheck.hasLikelyOverflow(
            packetCount: 4_221_055, framesPerPacket: 1_024, sampleRate: 32_000, reportedSeconds: reportedSeconds
        ))
    }

    @Test("Leere oder unbrauchbare Paketdaten")
    func invalidPacketData() {
        #expect(!AACDurationCheck.hasLikelyOverflow(
            packetCount: 0, framesPerPacket: 1_024, sampleRate: 32_000, reportedSeconds: 855.966
        ))
        #expect(!AACDurationCheck.hasLikelyOverflow(
            packetCount: 4_221_055, framesPerPacket: 0, sampleRate: 32_000, reportedSeconds: 855.966
        ))
        #expect(!AACDurationCheck.hasLikelyOverflow(
            packetCount: 4_221_055, framesPerPacket: 1_024, sampleRate: 0, reportedSeconds: 855.966
        ))
    }
}
