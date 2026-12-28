# Voice calls, typed messages and dictation

## Current behavior

The phone button in a local bot's chat header starts the existing live voice mode. It is a real speech-to-speech stream, not speech-to-text dictation. OpenAI Realtime or Gemini Live receives audio and responds in audio; tools still run through the bot's worker and permission checks. The global Talk pill, shortcut, tray/menu and stop controls remain available.

There is one live voice run at a time. It opens the bot's existing chat and temporarily changes its model to the configured speech-to-speech model; ending restores the previous text model. **Both sides' transcribed words and tool results are saved in the existing chat.** Typed input during a live call may also be routed to the same voice model. The header tooltip explicitly says the conversation is saved in chat. Current voice mode requires the voice-enabled local build and a local bot with a compatible provider configured.

The text composer now contains no live-call launcher. Dictation is a distinct, future input capability: speech-to-text would fill the editable draft, not start a conversation or send a message without the person's action. No dictation or storage changes are included in the header relocation.

## Proposed follow-up: distinct live-call session

A separate call record is more than a UI filter: it changes what is saved, where tool calls run and what the ordinary bot chat sees.

- Add a durable call ID and a separately stored call session linked to the bot and originating chat (and channel/message/thread ID when started in a channel). Start/stop/reconnect and permission decisions refer to that exact call ID. A call history is not a normal bot transcript.
- Give the speech model the bot's identity and necessary conversation context, but persist its transcript and tool records only to the call session. Do not append raw heard/said turns to the ordinary bot chat or change its text-model state when calls start/end. The call UI can show its own live transcript, connection state, and end/interrupt controls.
- Retain existing permission checks and delegate tools through the established worker/session boundary. Artifacts or explicit follow-up work intended for chat can be linked/published deliberately, with call ID and source provenance (including the original channel/thread where applicable). Do not silently publish every utterance, inferred decision, or private transcript.
- Define, surface and test call history retention and deletion semantics before offering separate or ephemeral calls. If a transcript is retained locally, say so clearly; if cloud provider audio/metadata retention differs, do not promise an unrecorded call. Keep existing saved transcripts intact; no retroactive removal or migration without an explicit policy.
- Separately implement mic dictation as draft-only speech-to-text with a clear record/stop interaction, editable output, and no automatic send. Typing remains the main chat mode; intentional publication from a call is independent of it.
- Verify isolation, call cancellation and reconnection, tool approval/sandbox boundaries, durable outcome delivery, provenance and explicit publication before changing the default voice storage behavior.

This separation needs a dedicated implementation and privacy/retention design review. The header move does not provide selective publication or a new call session today.
