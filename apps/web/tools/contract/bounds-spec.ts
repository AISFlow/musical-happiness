/** Declarative mapping from `contracts/openapi.json` constraints to `contract-bounds.ts` exports. */

export type BoundKey =
  | 'minLength'
  | 'maxLength'
  | 'minItems'
  | 'maxItems'
  | 'maxProperties'
  | 'minimum'
  | 'maximum'
  | 'exclusiveMinimum'
  | 'pattern';

export type Spec =
  | { kind: 'schema'; name: string; bound: BoundKey }
  | { kind: 'prop'; name: string; prop: string; bound: BoundKey }
  | { kind: 'item'; name: string; prop: string; bound: BoundKey }
  | { kind: 'variant'; name: string; tag: string; value: string; prop: string; bound: BoundKey }
  | { kind: 'query'; op: string; param: string; bound: BoundKey }
  | { kind: 'limit'; key: string };

const s = (name: string, bound: BoundKey): Spec => ({ kind: 'schema', name, bound });
const p = (name: string, prop: string, bound: BoundKey): Spec => ({
  kind: 'prop',
  name,
  prop,
  bound,
});
const item = (name: string, prop: string, bound: BoundKey): Spec => ({
  kind: 'item',
  name,
  prop,
  bound,
});
const v = (name: string, tag: string, value: string, prop: string, bound: BoundKey): Spec => ({
  kind: 'variant',
  name,
  tag,
  value,
  prop,
  bound,
});
const q = (op: string, param: string, bound: BoundKey): Spec => ({
  kind: 'query',
  op,
  param,
  bound,
});
const lim = (key: string): Spec => ({ kind: 'limit', key });

export const BOUND_SPECS: Readonly<Record<string, Readonly<Record<string, Spec>>>> = {
  AUTOMATIONS: {
    perBoard: lim('automationsPerBoard'),
    nameMaxChars: p('AutomationSettings', 'name', 'maxLength'),
    conditionsMax: p('AutomationSettings', 'conditions', 'maxItems'),
    actionsMax: p('AutomationSettings', 'actions', 'maxItems'),
    textMaxChars: v('AutomationAction', 'type', 'addComment', 'text', 'maxLength'),
    daysMax: v('AutomationValue', 'kind', 'today', 'days', 'maximum'),
    notifyMax: v('AutomationAction', 'type', 'notifyUsers', 'userIds', 'maxItems'),
  },
  AI: {
    assistPromptMaxChars: p('AiAssistRequest', 'prompt', 'maxLength'),
    assistExcerptMaxChars: p('AiAssistRequest', 'excerpt', 'maxLength'),
    actionItemTitleMaxChars: p('AiActionItem', 'title', 'maxLength'),
    actionItemNotesMaxChars: p('AiActionItem', 'notes', 'maxLength'),
    workspaceQuestionMaxChars: p('WorkspaceAiAskRequest', 'question', 'maxLength'),
    workspaceScopeContainersMax: p('WorkspaceAiAskRequest', 'scopeContainerIds', 'maxItems'),
    autofillMaxCards: p('BoardAiAutofillRequest', 'cardIds', 'maxItems'),
    autofillCustomInstructionMaxChars: p(
      'BoardAiAutofillRequest',
      'customInstruction',
      'maxLength',
    ),
    autofillOfferedOptionsMax: lim('aiAutofillOfferedOptionsMax'),
  },
  PERSON_NAME: {
    maxCredentials: p('AccountChange', 'credentials', 'maxItems'),
    namePartMaxChars: p('AccountChange', 'firstName', 'maxLength'),
  },
  PASSWORD: {
    minLength: p('RegisterRequest', 'password', 'minLength'),
    twoClassMinLength: lim('passwordTwoClassMinLength'),
    maxBytes: lim('passwordMaxBytes'),
    emailLocalPartMinChars: lim('passwordEmailLocalPartMinChars'),
    maxConsecutiveIdenticalChars: lim('passwordMaxConsecutiveIdenticalChars'),
  },
  HANDLE: {
    maxChars: p('AccountChange', 'username', 'maxLength'),
    baseMaxChars: lim('handleBaseMaxLength'),
    fallback: lim('fallbackHandle'),
  },
  NAMES: {
    usernameMaxChars: p('AccountChange', 'username', 'maxLength'),
    displayNameMaxChars: p('AccountChange', 'customName', 'maxLength'),
    languageMaxChars: p('SettingsChange', 'language', 'maxLength'),
    organizationNameMaxChars: p('NewOrganization', 'name', 'maxLength'),
    workspaceNameMaxChars: p('WorkspaceName', 'name', 'maxLength'),
    teamNameMaxChars: p('TeamName', 'name', 'maxLength'),
    passkeyLabelMaxChars: p('NewPasskey', 'label', 'maxLength'),
  },
  CATALOG: {
    titleMaxChars: p('CreateCatalog', 'title', 'maxLength'),
    iconMaxChars: p('CreateCatalog', 'icon', 'maxLength'),
    descriptionMaxChars: p('CreateCatalog', 'description', 'maxLength'),
    entryTitleMaxChars: p('CreateCatalogEntry', 'title', 'maxLength'),
    entrySubtitleMaxChars: p('CreateCatalogEntry', 'subtitle', 'maxLength'),
    entryOneLinerMaxChars: p('CreateCatalogEntry', 'oneLiner', 'maxLength'),
    entryNotesMaxChars: p('CreateCatalogEntry', 'notes', 'maxLength'),
    entryMaxTags: p('CreateCatalogEntry', 'tags', 'maxItems'),
    entryTagMaxChars: item('CreateCatalogEntry', 'tags', 'maxLength'),
    entryPlaceNameMaxChars: p('CreateCatalogEntry', 'placeName', 'maxLength'),
    entryRegionMaxChars: p('CreateCatalogEntry', 'region', 'maxLength'),
    entryAddressMaxChars: p('CreateCatalogEntry', 'formattedAddress', 'maxLength'),
    entryMapsUrlMaxChars: p('CreateCatalogEntry', 'mapsUrl', 'maxLength'),
    entryRatingHalfMin: p('CreateCatalogEntry', 'ratingHalf', 'minimum'),
    entryRatingHalfMax: p('CreateCatalogEntry', 'ratingHalf', 'maximum'),
    coverMaxBytes: lim('catalogCoverMaxBytes'),
  },
  TITLES: {
    blockTitleMaxChars: p('Block', 'title', 'maxLength'),
    containerTitleMaxChars: p('Container', 'title', 'maxLength'),
  },
  FORMS: {
    perBoard: lim('formsPerBoard'),
    fieldsMax: p('BoardFormSettings', 'fields', 'maxItems'),
    titleMaxChars: p('BoardFormSettings', 'title', 'maxLength'),
    labelMaxChars: p('FormField', 'label', 'maxLength'),
    helpTextMaxChars: p('FormField', 'helpText', 'maxLength'),
    conditionsMax: p('FormField', 'conditions', 'maxItems'),
    textMaxChars: p('BoardFormSettings', 'description', 'maxLength'),
    answerMaxChars: lim('formAnswerMaxChars'),
    submissionTitleMaxChars: p('FormSubmission', 'title', 'maxLength'),
    submissionNoteMaxChars: p('FormSubmission', 'note', 'maxLength'),
    assignmentOptionsMax: p('RandomAssignment', 'optionIds', 'maxItems'),
  },
  BOOKING: {
    bufferMinutesMax: p('BookingWindow', 'bufferBeforeMinutes', 'maximum'),
    perDayMax: p('BookingWindow', 'maxBookingsPerDay', 'maximum'),
  },
  CANVAS: {
    positionsMax: s('CanvasPositions', 'maxProperties'),
    coordinateMin: p('CanvasPoint', 'x', 'minimum'),
    coordinateMax: p('CanvasPoint', 'x', 'maximum'),
  },
  SEARCH: {
    siteQueryMaxChars: q('searchPublicSite', 'q', 'maxLength'),
    siteLimitMax: q('searchPublicSite', 'limit', 'maximum'),
    contentQueryMaxChars: q('searchWorkspaceContent', 'q', 'maxLength'),
    contentLimitMax: q('searchWorkspaceContent', 'limit', 'maximum'),
    readerQueryMaxChars: q('listReaderItems', 'q', 'maxLength'),
    goalQueryMaxChars: q('listGoals', 'q', 'maxLength'),
    libraryQueryMaxChars: q('searchLibraryPapers', 'q', 'maxLength'),
  },
  CARDS: {
    orderMaxChars: lim('cardOrderMaxChars'),
    orderStoredMaxChars: p('Card', 'order', 'maxLength'),
    idPrefixMinChars: p('Container', 'cardIdPrefix', 'minLength'),
    idPrefixMaxChars: p('Container', 'cardIdPrefix', 'maxLength'),
    idPrefixPattern: p('Container', 'cardIdPrefix', 'pattern'),
    maxDepth: lim('maxCardDepth'),
  },
  RELATIONS: {
    maxLinks: s('RelationLinks', 'maxItems'),
    lagDaysMin: p('RelationLink', 'lagDays', 'minimum'),
    lagDaysMax: p('RelationLink', 'lagDays', 'maximum'),
  },
  TIME_ENTRY: {
    noteMaxChars: p('CreateTimeEntryRequest', 'note', 'maxLength'),
    timestampMinMillis: p('CreateTimeEntryRequest', 'startedAt', 'minimum'),
    timestampMaxMillis: p('CreateTimeEntryRequest', 'startedAt', 'maximum'),
  },
  JOURNAL: {
    titleMaxChars: p('NewJournalEntry', 'title', 'maxLength'),
    maxTags: p('NewJournalEntry', 'tags', 'maxItems'),
    tagMaxChars: item('NewJournalEntry', 'tags', 'maxLength'),
    listLimitMax: q('listJournalEntries', 'limit', 'maximum'),
  },
  DIARY: {
    noteMaxChars: p('NewDiaryEntry', 'weather', 'maxLength'),
  },
  GRAPH: {
    defaultLimit: lim('graphDefaultLimit'),
    maxLimit: q('getWorkspaceGraph', 'limit', 'maximum'),
    localMaxNodes: lim('graphLocalMaxNodes'),
    depthMin: q('getWorkspaceGraph', 'depth', 'minimum'),
    depthMax: q('getWorkspaceGraph', 'depth', 'maximum'),
  },
  PAGINATION: {
    perPageMin: q('getCards', 'perPage', 'minimum'),
    perPageMax: q('getCards', 'perPage', 'maximum'),
  },
  FSRS: {
    cardTextMaxChars: p('CreateFsrsCard', 'front', 'maxLength'),
    clozeIndexMin: p('CreateFsrsCard', 'clozeIndex', 'minimum'),
    clozeIndexMax: p('CreateFsrsCard', 'clozeIndex', 'maximum'),
    maxTags: p('CreateFsrsCard', 'tags', 'maxItems'),
    tagMaxChars: item('CreateFsrsCard', 'tags', 'maxLength'),
    sourceTargetIdMaxChars: p('FsrsSourceAnchor', 'targetId', 'maxLength'),
    sourcePageMin: p('FsrsSourceAnchor', 'pageNumber', 'minimum'),
    sourcePageMax: p('FsrsSourceAnchor', 'pageNumber', 'maximum'),
    sourceSectionAnchorMaxChars: p('FsrsSourceAnchor', 'sectionAnchor', 'maxLength'),
    sourceQuoteMaxChars: p('FsrsSourceAnchor', 'quote', 'maxLength'),
    listLimitMax: q('listFsrsCards', 'limit', 'maximum'),
  },
  LATEX: {
    maxChars: lim('latexMaxChars'),
  },
  TRIP: {
    titleMaxChars: p('NewTripExpense', 'title', 'maxLength'),
    shortMaxChars: p('NewTripTraveler', 'role', 'maxLength'),
    notesMaxChars: p('NewTripExpense', 'notes', 'maxLength'),
    amountMinorMin: p('NewTripExpense', 'amountMinor', 'minimum'),
    amountMinorMax: p('NewTripExpense', 'amountMinor', 'maximum'),
    currencyMinChars: p('NewTripExpense', 'currency', 'minLength'),
    currencyMaxChars: p('NewTripExpense', 'currency', 'maxLength'),
    currencyPattern: p('NewTripExpense', 'currency', 'pattern'),
    maxSplitsPerExpense: p('NewTripExpense', 'splits', 'maxItems'),
    maxFileIds: p('NewTripExpense', 'fileIds', 'maxItems'),
    sortOrderMin: p('NewTripTraveler', 'sortOrder', 'minimum'),
    sortOrderMax: p('NewTripTraveler', 'sortOrder', 'maximum'),
  },
  PRODUCT_STATS: {
    suppressionThreshold: lim('productStatsSuppressionThreshold'),
  },
  ORG_SETTINGS: {
    aiApiKeyMaxChars: p('OrgAiSettingsChange', 'apiKey', 'maxLength'),
    aiBaseUrlMaxChars: p('OrgAiSettingsChange', 'baseUrl', 'maxLength'),
    aiModelMaxChars: p('OrgAiSettingsChange', 'model', 'maxLength'),
    embeddingsModelMaxChars: p('OrgEmbeddingsChange', 'model', 'maxLength'),
    embeddingsEndpointMaxChars: p('OrgEmbeddingsChange', 'endpoint', 'maxLength'),
    embeddingsApiKeyMaxChars: p('OrgEmbeddingsChange', 'apiKey', 'maxLength'),
    geoApiKeyMaxChars: p('OrgGeoSettingsChange', 'apiKey', 'maxLength'),
  },
  WEBHOOKS: {
    urlMaxChars: p('NewWebhookEndpoint', 'url', 'maxLength'),
    descriptionMaxChars: p('NewWebhookEndpoint', 'description', 'maxLength'),
  },
  GOALS: {
    titleMaxChars: p('CreateGoal', 'title', 'maxLength'),
    descriptionMaxChars: p('CreateGoal', 'description', 'maxLength'),
    periodLabelMaxChars: p('CreateGoal', 'periodLabel', 'maxLength'),
    keyResultUnitMaxChars: p('CreateKeyResult', 'unit', 'maxLength'),
    keyResultValueMin: p('CreateKeyResult', 'targetValue', 'minimum'),
    keyResultValueMax: p('CreateKeyResult', 'targetValue', 'maximum'),
    keyResultWeightExclusiveMin: p('CreateKeyResult', 'weight', 'exclusiveMinimum'),
    keyResultWeightMax: p('CreateKeyResult', 'weight', 'maximum'),
    checkinNoteMaxChars: p('CreateGoalCheckin', 'progressNote', 'maxLength'),
    checkinLimitMax: q('listGoalCheckins', 'limit', 'maximum'),
  },
  ROUTINES: {
    titleMaxChars: p('CreateRoutine', 'title', 'maxLength'),
    iconMaxChars: p('CreateRoutine', 'icon', 'maxLength'),
    unitMaxChars: p('CreateRoutine', 'unit', 'maxLength'),
    noteMaxChars: p('PutRoutineLog', 'note', 'maxLength'),
    valueMin: p('PutRoutineLog', 'value', 'minimum'),
    valueMax: p('PutRoutineLog', 'value', 'maximum'),
    targetDaysPerWeekMin: p('CreateRoutine', 'targetDaysPerWeek', 'minimum'),
    targetDaysPerWeekMax: p('CreateRoutine', 'targetDaysPerWeek', 'maximum'),
  },
  CARD_TEMPLATES: {
    perBoard: lim('cardTemplatesPerBoard'),
    nameMaxChars: p('NewBoardCardTemplate', 'name', 'maxLength'),
    iconMaxChars: p('NewBoardCardTemplate', 'icon', 'maxLength'),
    titlePatternMaxChars: p('NewBoardCardTemplate', 'titlePattern', 'maxLength'),
    bodyMarkdownMaxBytes: lim('cardTemplateBodyMarkdownMaxBytes'),
  },
  INLINE_COMMENTS: {
    anchorQuoteMaxChars: p('NewInlineCommentThread', 'anchorQuote', 'maxLength'),
    bodyMaxChars: p('NewInlineCommentThread', 'body', 'maxLength'),
    mentionsMax: p('NewInlineCommentThread', 'mentions', 'maxItems'),
  },
  FEEDBACK: {
    summaryMaxChars: p('FeedbackSubmissionRequest', 'summary', 'maxLength'),
    messageMaxChars: p('FeedbackSubmissionRequest', 'message', 'maxLength'),
    contactEmailMaxBytes: lim('emailMaxBytes'),
  },
  READER: {
    urlMaxChars: p('ClipReaderUrl', 'url', 'maxLength'),
    maxTags: p('ClipReaderUrl', 'tags', 'maxItems'),
    tagMaxChars: item('ClipReaderUrl', 'tags', 'maxLength'),
    folderMaxChars: p('CreateReaderFeed', 'folder', 'maxLength'),
    feedTitleMaxChars: p('PatchReaderFeed', 'title', 'maxLength'),
    highlightQuoteMaxChars: p('CreateReaderHighlight', 'quoteText', 'maxLength'),
    highlightNoteMaxChars: p('CreateReaderHighlight', 'note', 'maxLength'),
    highlightOffsetMax: p('CreateReaderHighlight', 'endOffset', 'maximum'),
    listLimitMax: q('listReaderItems', 'limit', 'maximum'),
  },
  PAPERS: {
    citationQuoteMaxChars: p('CreateCitationRequest', 'quote', 'maxLength'),
    citationPageMin: p('CreateCitationRequest', 'page', 'minimum'),
    citationPageMax: p('CreateCitationRequest', 'page', 'maximum'),
    visibilityBatchMinItems: p('BatchVisibilityRequest', 'items', 'minItems'),
    visibilityBatchMaxItems: p('BatchVisibilityRequest', 'items', 'maxItems'),
  },
  TOKENS: {
    apiTokenNameMaxChars: p('NewApiToken', 'name', 'maxLength'),
    apiTokenWorkspacesMax: p('NewApiToken', 'workspaceIds', 'maxItems'),
    apiTokenExpiresMinDays: p('NewApiToken', 'expiresInDays', 'minimum'),
    apiTokenExpiresMaxDays: p('NewApiToken', 'expiresInDays', 'maximum'),
    davTokenNameMaxChars: p('NewDavToken', 'name', 'maxLength'),
    davTokenExpiresMinDays: p('NewDavToken', 'expiresInDays', 'minimum'),
    davTokenExpiresMaxDays: p('NewDavToken', 'expiresInDays', 'maximum'),
  },
  SEALS: {
    noteMaxChars: p('CreateRevisionSealRequest', 'note', 'maxLength'),
    listLimitMax: q('listPageRevisionSeals', 'limit', 'maximum'),
  },
  WAITLIST: {
    emailMaxBytes: lim('emailMaxBytes'),
    noteMaxChars: p('JoinWaitlistRequest', 'note', 'maxLength'),
    languageMaxChars: p('JoinWaitlistRequest', 'language', 'maxLength'),
    valveReasonMaxChars: p('UpdateSignupValveRequest', 'reason', 'maxLength'),
  },
  CONTAINERS: {
    titleMaxChars: p('Container', 'title', 'maxLength'),
    descriptionMaxChars: p('Container', 'description', 'maxLength'),
    categoryNameMaxChars: p('NewCategory', 'name', 'maxLength'),
    propertyNameMaxChars: p('CardPropertyDefinition', 'name', 'maxLength'),
    initialMembersMax: p('InitialContainerMembers', 'users', 'maxItems'),
  },
  IMPORTS: {
    maxEntries: lim('maxImportEntries'),
  },
};
