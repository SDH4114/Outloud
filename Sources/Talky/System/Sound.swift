import AppKit
import CoreAudio

/// A microphone, or something to hear with.
struct SoundDevice: Identifiable, Hashable {
    /// Stays the same when the device is unplugged and comes back.
    let id: String
    let name: String
    let number: AudioDeviceID
}

/// The Mac's sound hardware.
nonisolated enum Sound {
    static func microphones() -> [SoundDevice] { devices(kAudioDevicePropertyScopeInput) }
    static func outputs() -> [SoundDevice] { devices(kAudioDevicePropertyScopeOutput) }

    private static func devices(_ scope: AudioObjectPropertyScope) -> [SoundDevice] {
        let system = AudioObjectID(kAudioObjectSystemObject)
        var address = address(kAudioHardwarePropertyDevices)
        var size: UInt32 = 0
        guard AudioObjectGetPropertyDataSize(system, &address, 0, nil, &size) == noErr else { return [] }
        var numbers = [AudioDeviceID](repeating: 0, count: Int(size) / MemoryLayout<AudioDeviceID>.size)
        guard AudioObjectGetPropertyData(system, &address, 0, nil, &size, &numbers) == noErr else { return [] }
        return numbers.compactMap { number in
            var streams = Self.address(kAudioDevicePropertyStreams, scope)
            var size: UInt32 = 0
            guard AudioObjectGetPropertyDataSize(number, &streams, 0, nil, &size) == noErr, size > 0,
                let id = text(number, kAudioDevicePropertyDeviceUID), let name = text(number, kAudioObjectPropertyName),
                // Made up by macOS while an app records.
                !id.hasPrefix("CADefaultDeviceAggregate")
            else { return nil }
            return SoundDevice(id: id, name: name, number: number)
        }
    }

    private static func address(
        _ selector: AudioObjectPropertySelector, _ scope: AudioObjectPropertyScope = kAudioObjectPropertyScopeGlobal
    ) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress(mSelector: selector, mScope: scope, mElement: kAudioObjectPropertyElementMain)
    }

    private static func text(_ device: AudioDeviceID, _ selector: AudioObjectPropertySelector) -> String? {
        var address = address(selector)
        var value: Unmanaged<CFString>?
        var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
        guard AudioObjectGetPropertyData(device, &address, 0, nil, &size, &value) == noErr else { return nil }
        return value?.takeRetainedValue() as String?
    }

    // MARK: - Muting

    static var defaultOutput: AudioDeviceID? {
        var address = address(kAudioHardwarePropertyDefaultOutputDevice)
        var device = AudioDeviceID(0)
        var size = UInt32(MemoryLayout<AudioDeviceID>.size)
        let status = AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject), &address, 0, nil, &size, &device)
        return status == noErr && device != 0 ? device : nil
    }

    static func isMuted(_ device: AudioDeviceID) -> Bool? {
        var address = address(kAudioDevicePropertyMute, kAudioDevicePropertyScopeOutput)
        var value: UInt32 = 0
        var size = UInt32(MemoryLayout<UInt32>.size)
        return AudioObjectGetPropertyData(device, &address, 0, nil, &size, &value) == noErr ? value != 0 : nil
    }

    @discardableResult
    static func setMuted(_ muted: Bool, _ device: AudioDeviceID) -> Bool {
        var address = address(kAudioDevicePropertyMute, kAudioDevicePropertyScopeOutput)
        var value: UInt32 = muted ? 1 : 0
        return AudioObjectSetPropertyData(device, &address, 0, nil, UInt32(MemoryLayout<UInt32>.size), &value) == noErr
    }
}

/// Quiets the Mac while someone talks, and only ever undoes its own muting.
final class Hush {
    private var muted: AudioDeviceID?

    func begin() {
        guard muted == nil, let device = Sound.defaultOutput, Sound.isMuted(device) == false, Sound.setMuted(true, device) else { return }
        muted = device
    }

    func end() {
        if let muted { Sound.setMuted(false, muted) }
        muted = nil
    }
}

/// The short sounds when listening starts and ends.
enum Cue {
    static func play(_ name: String, _ preferences: Preferences) {
        guard preferences.playsSounds, let sound = NSSound(named: name)?.copy() as? NSSound else { return }
        // A device that's gone would make the sound fail; the system's own is better than nothing.
        if let id = preferences.soundDevice, Sound.outputs().contains(where: { $0.id == id }) { sound.playbackDeviceIdentifier = id }
        sound.volume = Float(preferences.soundVolume)
        sound.play()
    }
}
