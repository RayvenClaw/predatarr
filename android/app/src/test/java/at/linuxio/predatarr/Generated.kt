// Written by android/scripts/wire.py from web/src/api/openapi.json. Do not edit.

package at.linuxio.predatarr

import at.linuxio.predatarr.data.gen.AliasIn as AliasIn_
import at.linuxio.predatarr.data.gen.AliasOut as AliasOut_
import at.linuxio.predatarr.data.gen.Alternative as Alternative_
import at.linuxio.predatarr.data.gen.AlternativeTrace as AlternativeTrace_
import at.linuxio.predatarr.data.gen.AnotherIn as AnotherIn_
import at.linuxio.predatarr.data.gen.AnotherOut as AnotherOut_
import at.linuxio.predatarr.data.gen.Answer as Answer_
import at.linuxio.predatarr.data.gen.AnswerCountsOut as AnswerCountsOut_
import at.linuxio.predatarr.data.gen.AnswerGroupOut as AnswerGroupOut_
import at.linuxio.predatarr.data.gen.AnswerHourOut as AnswerHourOut_
import at.linuxio.predatarr.data.gen.AnswerKindOut as AnswerKindOut_
import at.linuxio.predatarr.data.gen.AnswerOriginOut as AnswerOriginOut_
import at.linuxio.predatarr.data.gen.AnswersOut as AnswersOut_
import at.linuxio.predatarr.data.gen.ApiKeyInfo as ApiKeyInfo_
import at.linuxio.predatarr.data.gen.ArrRequestOut as ArrRequestOut_
import at.linuxio.predatarr.data.gen.Assignments as Assignments_
import at.linuxio.predatarr.data.gen.AudioLanguageIn as AudioLanguageIn_
import at.linuxio.predatarr.data.gen.AudioLanguageOut as AudioLanguageOut_
import at.linuxio.predatarr.data.gen.AudioLanguageState as AudioLanguageState_
import at.linuxio.predatarr.data.gen.AudioRule as AudioRule_
import at.linuxio.predatarr.data.gen.AuditEntry as AuditEntry_
import at.linuxio.predatarr.data.gen.BazarrOut as BazarrOut_
import at.linuxio.predatarr.data.gen.BazarrPut as BazarrPut_
import at.linuxio.predatarr.data.gen.BazarrTest as BazarrTest_
import at.linuxio.predatarr.data.gen.BazarrTestResult as BazarrTestResult_
import at.linuxio.predatarr.data.gen.BlockedGroup as BlockedGroup_
import at.linuxio.predatarr.data.gen.BulkChecks as BulkChecks_
import at.linuxio.predatarr.data.gen.BulkChecksResult as BulkChecksResult_
import at.linuxio.predatarr.data.gen.BulkEdit as BulkEdit_
import at.linuxio.predatarr.data.gen.CacheOut as CacheOut_
import at.linuxio.predatarr.data.gen.CacheSettingsOut as CacheSettingsOut_
import at.linuxio.predatarr.data.gen.CandidateDetail as CandidateDetail_
import at.linuxio.predatarr.data.gen.CapsOut as CapsOut_
import at.linuxio.predatarr.data.gen.CastIn as CastIn_
import at.linuxio.predatarr.data.gen.CastLink as CastLink_
import at.linuxio.predatarr.data.gen.CategoryOut as CategoryOut_
import at.linuxio.predatarr.data.gen.ChanceOut as ChanceOut_
import at.linuxio.predatarr.data.gen.ChannelOut as ChannelOut_
import at.linuxio.predatarr.data.gen.ClaimCount as ClaimCount_
import at.linuxio.predatarr.data.gen.ClaimOut as ClaimOut_
import at.linuxio.predatarr.data.gen.ClaimSummaryOut as ClaimSummaryOut_
import at.linuxio.predatarr.data.gen.ClauseTrace as ClauseTrace_
import at.linuxio.predatarr.data.gen.ClientCreated as ClientCreated_
import at.linuxio.predatarr.data.gen.ClientIn as ClientIn_
import at.linuxio.predatarr.data.gen.ClientNote as ClientNote_
import at.linuxio.predatarr.data.gen.ClientOut as ClientOut_
import at.linuxio.predatarr.data.gen.CollectionPart as CollectionPart_
import at.linuxio.predatarr.data.gen.CollectionPreset as CollectionPreset_
import at.linuxio.predatarr.data.gen.CollectionsOut as CollectionsOut_
import at.linuxio.predatarr.data.gen.ComplianceMark as ComplianceMark_
import at.linuxio.predatarr.data.gen.ComplianceOut as ComplianceOut_
import at.linuxio.predatarr.data.gen.CompliancePoint as CompliancePoint_
import at.linuxio.predatarr.data.gen.ComplianceSeries as ComplianceSeries_
import at.linuxio.predatarr.data.gen.ConnectionTest as ConnectionTest_
import at.linuxio.predatarr.data.gen.ContinueItem as ContinueItem_
import at.linuxio.predatarr.data.gen.Count as Count_
import at.linuxio.predatarr.data.gen.CreateApiKey as CreateApiKey_
import at.linuxio.predatarr.data.gen.CreateUser as CreateUser_
import at.linuxio.predatarr.data.gen.CreatedApiKey as CreatedApiKey_
import at.linuxio.predatarr.data.gen.DecisionOut as DecisionOut_
import at.linuxio.predatarr.data.gen.DelayApply as DelayApply_
import at.linuxio.predatarr.data.gen.DelayOut as DelayOut_
import at.linuxio.predatarr.data.gen.DelayTag as DelayTag_
import at.linuxio.predatarr.data.gen.DetachPart as DetachPart_
import at.linuxio.predatarr.data.gen.DetachReport as DetachReport_
import at.linuxio.predatarr.data.gen.DeviceCertificate as DeviceCertificate_
import at.linuxio.predatarr.data.gen.DiscoveryActionResult as DiscoveryActionResult_
import at.linuxio.predatarr.data.gen.DiscoveryActions as DiscoveryActions_
import at.linuxio.predatarr.data.gen.DiscoveryCount as DiscoveryCount_
import at.linuxio.predatarr.data.gen.DiscoveryPreviewSample as DiscoveryPreviewSample_
import at.linuxio.predatarr.data.gen.DiscoverySettings as DiscoverySettings_
import at.linuxio.predatarr.data.gen.DiscoveryStatus as DiscoveryStatus_
import at.linuxio.predatarr.data.gen.Disk as Disk_
import at.linuxio.predatarr.data.gen.DownloadClientOut as DownloadClientOut_
import at.linuxio.predatarr.data.gen.DubLanguage as DubLanguage_
import at.linuxio.predatarr.data.gen.DubMark as DubMark_
import at.linuxio.predatarr.data.gen.DubReport as DubReport_
import at.linuxio.predatarr.data.gen.DubScope as DubScope_
import at.linuxio.predatarr.data.gen.EntryProgress as EntryProgress_
import at.linuxio.predatarr.data.gen.EpisodeOffsetOut as EpisodeOffsetOut_
import at.linuxio.predatarr.data.gen.EpubBlock as EpubBlock_
import at.linuxio.predatarr.data.gen.EpubChapter as EpubChapter_
import at.linuxio.predatarr.data.gen.EpubChapterRef as EpubChapterRef_
import at.linuxio.predatarr.data.gen.EpubInfo as EpubInfo_
import at.linuxio.predatarr.data.gen.EpubRun as EpubRun_
import at.linuxio.predatarr.data.gen.ErrorCountOut as ErrorCountOut_
import at.linuxio.predatarr.data.gen.Evidence as Evidence_
import at.linuxio.predatarr.data.gen.Explanation as Explanation_
import at.linuxio.predatarr.data.gen.ExternalSub as ExternalSub_
import at.linuxio.predatarr.data.gen.ExtraFilesFix as ExtraFilesFix_
import at.linuxio.predatarr.data.gen.ExtraFilesOut as ExtraFilesOut_
import at.linuxio.predatarr.data.gen.FacetCount as FacetCount_
import at.linuxio.predatarr.data.gen.FacetValue as FacetValue_
import at.linuxio.predatarr.data.gen.Facets as Facets_
import at.linuxio.predatarr.data.gen.FetchStatus as FetchStatus_
import at.linuxio.predatarr.data.gen.Fields as Fields_
import at.linuxio.predatarr.data.gen.FileEvidence as FileEvidence_
import at.linuxio.predatarr.data.gen.FileFacts as FileFacts_
import at.linuxio.predatarr.data.gen.FilmCollection as FilmCollection_
import at.linuxio.predatarr.data.gen.FilterDay as FilterDay_
import at.linuxio.predatarr.data.gen.FilterDiagCount as FilterDiagCount_
import at.linuxio.predatarr.data.gen.FilterDiagFormatReport as FilterDiagFormatReport_
import at.linuxio.predatarr.data.gen.FilterDiagProfileReport as FilterDiagProfileReport_
import at.linuxio.predatarr.data.gen.FilterDiagReport as FilterDiagReport_
import at.linuxio.predatarr.data.gen.FilterDiagSample as FilterDiagSample_
import at.linuxio.predatarr.data.gen.FilterDiagSampleFormat as FilterDiagSampleFormat_
import at.linuxio.predatarr.data.gen.FilterDiagSampleProfile as FilterDiagSampleProfile_
import at.linuxio.predatarr.data.gen.FilterDiagTally as FilterDiagTally_
import at.linuxio.predatarr.data.gen.FilterEngine as FilterEngine_
import at.linuxio.predatarr.data.gen.FilterReport as FilterReport_
import at.linuxio.predatarr.data.gen.FilterRules as FilterRules_
import at.linuxio.predatarr.data.gen.FindingCounts as FindingCounts_
import at.linuxio.predatarr.data.gen.ForecastCheck as ForecastCheck_
import at.linuxio.predatarr.data.gen.ForecastEstimate as ForecastEstimate_
import at.linuxio.predatarr.data.gen.ForecastHeld as ForecastHeld_
import at.linuxio.predatarr.data.gen.ForecastOut as ForecastOut_
import at.linuxio.predatarr.data.gen.ForecastScenario as ForecastScenario_
import at.linuxio.predatarr.data.gen.FormatAnswer as FormatAnswer_
import at.linuxio.predatarr.data.gen.FormatChange as FormatChange_
import at.linuxio.predatarr.data.gen.FormatCounts as FormatCounts_
import at.linuxio.predatarr.data.gen.FormatRow as FormatRow_
import at.linuxio.predatarr.data.gen.FormatsApply as FormatsApply_
import at.linuxio.predatarr.data.gen.FormatsOut as FormatsOut_
import at.linuxio.predatarr.data.gen.GrabCheckOut as GrabCheckOut_
import at.linuxio.predatarr.data.gen.GroupBlockList as GroupBlockList_
import at.linuxio.predatarr.data.gen.GroupBlockOut as GroupBlockOut_
import at.linuxio.predatarr.data.gen.GroupHunt as GroupHunt_
import at.linuxio.predatarr.data.gen.Guide as Guide_
import at.linuxio.predatarr.data.gen.GuideProvider as GuideProvider_
import at.linuxio.predatarr.data.gen.GuideTier as GuideTier_
import at.linuxio.predatarr.data.gen.Health as Health_
import at.linuxio.predatarr.data.gen.HealthCheck as HealthCheck_
import at.linuxio.predatarr.data.gen.HealthOut as HealthOut_
import at.linuxio.predatarr.data.gen.HealthSummary as HealthSummary_
import at.linuxio.predatarr.data.gen.HeldLibrary as HeldLibrary_
import at.linuxio.predatarr.data.gen.HistoryDay as HistoryDay_
import at.linuxio.predatarr.data.gen.HistoryOut as HistoryOut_
import at.linuxio.predatarr.data.gen.HuntInfo as HuntInfo_
import at.linuxio.predatarr.data.gen.HuntItem as HuntItem_
import at.linuxio.predatarr.data.gen.HuntOut as HuntOut_
import at.linuxio.predatarr.data.gen.HuntOutcome as HuntOutcome_
import at.linuxio.predatarr.data.gen.HuntOverrides as HuntOverrides_
import at.linuxio.predatarr.data.gen.HuntStatus as HuntStatus_
import at.linuxio.predatarr.data.gen.IdName as IdName_
import at.linuxio.predatarr.data.gen.ImageRelease as ImageRelease_
import at.linuxio.predatarr.data.gen.ImageStateIn as ImageStateIn_
import at.linuxio.predatarr.data.gen.ImagesOut as ImagesOut_
import at.linuxio.predatarr.data.gen.ImportOut as ImportOut_
import at.linuxio.predatarr.data.gen.ImportedTarget as ImportedTarget_
import at.linuxio.predatarr.data.gen.IncExc as IncExc_
import at.linuxio.predatarr.data.gen.IndexerBulk as IndexerBulk_
import at.linuxio.predatarr.data.gen.IndexerBulkResult as IndexerBulkResult_
import at.linuxio.predatarr.data.gen.IndexerIn as IndexerIn_
import at.linuxio.predatarr.data.gen.IndexerLimitOut as IndexerLimitOut_
import at.linuxio.predatarr.data.gen.IndexerLimitsOut as IndexerLimitsOut_
import at.linuxio.predatarr.data.gen.IndexerOut as IndexerOut_
import at.linuxio.predatarr.data.gen.IndexerOutcome as IndexerOutcome_
import at.linuxio.predatarr.data.gen.IndexerOverlapOut as IndexerOverlapOut_
import at.linuxio.predatarr.data.gen.IndexerProgress as IndexerProgress_
import at.linuxio.predatarr.data.gen.IndexerStatsOut as IndexerStatsOut_
import at.linuxio.predatarr.data.gen.IndexerTest as IndexerTest_
import at.linuxio.predatarr.data.gen.IndexerTestResult as IndexerTestResult_
import at.linuxio.predatarr.data.gen.InstanceCreate as InstanceCreate_
import at.linuxio.predatarr.data.gen.InstanceFacet as InstanceFacet_
import at.linuxio.predatarr.data.gen.InstanceForecast as InstanceForecast_
import at.linuxio.predatarr.data.gen.InstancePatch as InstancePatch_
import at.linuxio.predatarr.data.gen.InstanceSettings as InstanceSettings_
import at.linuxio.predatarr.data.gen.Integrity as Integrity_
import at.linuxio.predatarr.data.gen.Inventory as Inventory_
import at.linuxio.predatarr.data.gen.InventoryIn as InventoryIn_
import at.linuxio.predatarr.data.gen.InventoryItem as InventoryItem_
import at.linuxio.predatarr.data.gen.ItemActions as ItemActions_
import at.linuxio.predatarr.data.gen.ItemDetail as ItemDetail_
import at.linuxio.predatarr.data.gen.ItemPage as ItemPage_
import at.linuxio.predatarr.data.gen.ItemSummary as ItemSummary_
import at.linuxio.predatarr.data.gen.JobOut as JobOut_
import at.linuxio.predatarr.data.gen.KeptNzb as KeptNzb_
import at.linuxio.predatarr.data.gen.KindStatsOut as KindStatsOut_
import at.linuxio.predatarr.data.gen.KindTime as KindTime_
import at.linuxio.predatarr.data.gen.LangTrace as LangTrace_
import at.linuxio.predatarr.data.gen.LanguageInfo as LanguageInfo_
import at.linuxio.predatarr.data.gen.LastRun as LastRun_
import at.linuxio.predatarr.data.gen.LastSync as LastSync_
import at.linuxio.predatarr.data.gen.LatencyOut as LatencyOut_
import at.linuxio.predatarr.data.gen.LibraryEntry as LibraryEntry_
import at.linuxio.predatarr.data.gen.LibraryFacets as LibraryFacets_
import at.linuxio.predatarr.data.gen.LibraryFormats as LibraryFormats_
import at.linuxio.predatarr.data.gen.LibraryPage as LibraryPage_
import at.linuxio.predatarr.data.gen.LinkIn as LinkIn_
import at.linuxio.predatarr.data.gen.LinkOut as LinkOut_
import at.linuxio.predatarr.data.gen.ListStatus as ListStatus_
import at.linuxio.predatarr.data.gen.ListedMoment as ListedMoment_
import at.linuxio.predatarr.data.gen.LoadImagesIn as LoadImagesIn_
import at.linuxio.predatarr.data.gen.LogEntry as LogEntry_
import at.linuxio.predatarr.data.gen.LogLevel as LogLevel_
import at.linuxio.predatarr.data.gen.LookupInstance as LookupInstance_
import at.linuxio.predatarr.data.gen.LookupProblem as LookupProblem_
import at.linuxio.predatarr.data.gen.LookupSearchIn as LookupSearchIn_
import at.linuxio.predatarr.data.gen.LookupTitle as LookupTitle_
import at.linuxio.predatarr.data.gen.LoopImport as LoopImport_
import at.linuxio.predatarr.data.gen.MappingOut as MappingOut_
import at.linuxio.predatarr.data.gen.Match as Match_
import at.linuxio.predatarr.data.gen.MatchIn as MatchIn_
import at.linuxio.predatarr.data.gen.MatchOut as MatchOut_
import at.linuxio.predatarr.data.gen.Me as Me_
import at.linuxio.predatarr.data.gen.MediaServerOut as MediaServerOut_
import at.linuxio.predatarr.data.gen.MediaServerTest as MediaServerTest_
import at.linuxio.predatarr.data.gen.Moment as Moment_
import at.linuxio.predatarr.data.gen.MomentIn as MomentIn_
import at.linuxio.predatarr.data.gen.MomentNote as MomentNote_
import at.linuxio.predatarr.data.gen.MomentPlace as MomentPlace_
import at.linuxio.predatarr.data.gen.MovieEvidence as MovieEvidence_
import at.linuxio.predatarr.data.gen.MovieSuggestion as MovieSuggestion_
import at.linuxio.predatarr.data.gen.NeededSecret as NeededSecret_
import at.linuxio.predatarr.data.gen.NotifyTestResult as NotifyTestResult_
import at.linuxio.predatarr.data.gen.NzbDeleteMany as NzbDeleteMany_
import at.linuxio.predatarr.data.gen.NzbEntry as NzbEntry_
import at.linuxio.predatarr.data.gen.NzbFolder as NzbFolder_
import at.linuxio.predatarr.data.gen.NzbFolderCreate as NzbFolderCreate_
import at.linuxio.predatarr.data.gen.NzbFolderIcon as NzbFolderIcon_
import at.linuxio.predatarr.data.gen.NzbImageUpload as NzbImageUpload_
import at.linuxio.predatarr.data.gen.NzbRename as NzbRename_
import at.linuxio.predatarr.data.gen.NzbSuggestApply as NzbSuggestApply_
import at.linuxio.predatarr.data.gen.NzbSuggestPreview as NzbSuggestPreview_
import at.linuxio.predatarr.data.gen.NzbSuggestRequest as NzbSuggestRequest_
import at.linuxio.predatarr.data.gen.NzbSuggestResult as NzbSuggestResult_
import at.linuxio.predatarr.data.gen.NzbSuggestion as NzbSuggestion_
import at.linuxio.predatarr.data.gen.OfflineCopy as OfflineCopy_
import at.linuxio.predatarr.data.gen.OriginalLanguageIn as OriginalLanguageIn_
import at.linuxio.predatarr.data.gen.OutcomeSummary as OutcomeSummary_
import at.linuxio.predatarr.data.gen.OutcomesOut as OutcomesOut_
import at.linuxio.predatarr.data.gen.OverlapOut as OverlapOut_
import at.linuxio.predatarr.data.gen.OverlapWithOut as OverlapWithOut_
import at.linuxio.predatarr.data.gen.ParsedRelease as ParsedRelease_
import at.linuxio.predatarr.data.gen.Part as Part_
import at.linuxio.predatarr.data.gen.PartialDate as PartialDate_
import at.linuxio.predatarr.data.gen.PasskeyOut as PasskeyOut_
import at.linuxio.predatarr.data.gen.PasskeyRename as PasskeyRename_
import at.linuxio.predatarr.data.gen.PasswordChange as PasswordChange_
import at.linuxio.predatarr.data.gen.PictureCue as PictureCue_
import at.linuxio.predatarr.data.gen.PicturePlace as PicturePlace_
import at.linuxio.predatarr.data.gen.PictureSegmentOut as PictureSegmentOut_
import at.linuxio.predatarr.data.gen.PlannedAction as PlannedAction_
import at.linuxio.predatarr.data.gen.Position as Position_
import at.linuxio.predatarr.data.gen.PositionIn as PositionIn_
import at.linuxio.predatarr.data.gen.PreflightReport as PreflightReport_
import at.linuxio.predatarr.data.gen.PreflightRow as PreflightRow_
import at.linuxio.predatarr.data.gen.PrequelAnswer as PrequelAnswer_
import at.linuxio.predatarr.data.gen.PresetFile as PresetFile_
import at.linuxio.predatarr.data.gen.PreviewChange as PreviewChange_
import at.linuxio.predatarr.data.gen.PreviewFlip as PreviewFlip_
import at.linuxio.predatarr.data.gen.PreviewOut as PreviewOut_
import at.linuxio.predatarr.data.gen.PreviewRequest as PreviewRequest_
import at.linuxio.predatarr.data.gen.PreviewSample as PreviewSample_
import at.linuxio.predatarr.data.gen.Problem as Problem_
import at.linuxio.predatarr.data.gen.ProfileAnswer as ProfileAnswer_
import at.linuxio.predatarr.data.gen.ProfileChange as ProfileChange_
import at.linuxio.predatarr.data.gen.ProfileFacet as ProfileFacet_
import at.linuxio.predatarr.data.gen.PropersFix as PropersFix_
import at.linuxio.predatarr.data.gen.PropersOut as PropersOut_
import at.linuxio.predatarr.data.gen.ProviderOut as ProviderOut_
import at.linuxio.predatarr.data.gen.ProviderStatus as ProviderStatus_
import at.linuxio.predatarr.data.gen.ProxyKeyOut as ProxyKeyOut_
import at.linuxio.predatarr.data.gen.ProxyKeyRotate as ProxyKeyRotate_
import at.linuxio.predatarr.data.gen.ProxyKeyStatus as ProxyKeyStatus_
import at.linuxio.predatarr.data.gen.ProxyOut as ProxyOut_
import at.linuxio.predatarr.data.gen.ProxyTestResult as ProxyTestResult_
import at.linuxio.predatarr.data.gen.PurgeIn as PurgeIn_
import at.linuxio.predatarr.data.gen.PurgeOut as PurgeOut_
import at.linuxio.predatarr.data.gen.QualityCount as QualityCount_
import at.linuxio.predatarr.data.gen.QualityInfo as QualityInfo_
import at.linuxio.predatarr.data.gen.QualityRule as QualityRule_
import at.linuxio.predatarr.data.gen.QualityTrace as QualityTrace_
import at.linuxio.predatarr.data.gen.QueueClientIn as QueueClientIn_
import at.linuxio.predatarr.data.gen.QueueClientOut as QueueClientOut_
import at.linuxio.predatarr.data.gen.QuotaIn as QuotaIn_
import at.linuxio.predatarr.data.gen.QuotaStatus as QuotaStatus_
import at.linuxio.predatarr.data.gen.RadarrDest as RadarrDest_
import at.linuxio.predatarr.data.gen.RecoveryCodes as RecoveryCodes_
import at.linuxio.predatarr.data.gen.RefreshIn as RefreshIn_
import at.linuxio.predatarr.data.gen.RejectionCount as RejectionCount_
import at.linuxio.predatarr.data.gen.ReleaseBrief as ReleaseBrief_
import at.linuxio.predatarr.data.gen.ReleaseCheckOut as ReleaseCheckOut_
import at.linuxio.predatarr.data.gen.ReleaseCheckState as ReleaseCheckState_
import at.linuxio.predatarr.data.gen.ReleaseImage as ReleaseImage_
import at.linuxio.predatarr.data.gen.ReleaseImages as ReleaseImages_
import at.linuxio.predatarr.data.gen.ReleaseOut as ReleaseOut_
import at.linuxio.predatarr.data.gen.ReleaseProfileAnswer as ReleaseProfileAnswer_
import at.linuxio.predatarr.data.gen.ReleasesQuery as ReleasesQuery_
import at.linuxio.predatarr.data.gen.Removal as Removal_
import at.linuxio.predatarr.data.gen.RenameOut as RenameOut_
import at.linuxio.predatarr.data.gen.ReplaceIn as ReplaceIn_
import at.linuxio.predatarr.data.gen.ReplacementCandidate as ReplacementCandidate_
import at.linuxio.predatarr.data.gen.ReplacementsIn as ReplacementsIn_
import at.linuxio.predatarr.data.gen.ReportedOut as ReportedOut_
import at.linuxio.predatarr.data.gen.RequestOut as RequestOut_
import at.linuxio.predatarr.data.gen.RequestsOut as RequestsOut_
import at.linuxio.predatarr.data.gen.ResetExhaustedResult as ResetExhaustedResult_
import at.linuxio.predatarr.data.gen.RestoreReport as RestoreReport_
import at.linuxio.predatarr.data.gen.Retention as Retention_
import at.linuxio.predatarr.data.gen.RetentionOut as RetentionOut_
import at.linuxio.predatarr.data.gen.RowCheck as RowCheck_
import at.linuxio.predatarr.data.gen.RuleDef as RuleDef_
import at.linuxio.predatarr.data.gen.RuleIn as RuleIn_
import at.linuxio.predatarr.data.gen.RuleOut as RuleOut_
import at.linuxio.predatarr.data.gen.RulePreview as RulePreview_
import at.linuxio.predatarr.data.gen.RulePreviewIn as RulePreviewIn_
import at.linuxio.predatarr.data.gen.Run as Run_
import at.linuxio.predatarr.data.gen.RunReport as RunReport_
import at.linuxio.predatarr.data.gen.SaveView as SaveView_
import at.linuxio.predatarr.data.gen.SavedSubtitles as SavedSubtitles_
import at.linuxio.predatarr.data.gen.SavedView as SavedView_
import at.linuxio.predatarr.data.gen.Schedule as Schedule_
import at.linuxio.predatarr.data.gen.SearchCopy as SearchCopy_
import at.linuxio.predatarr.data.gen.SearchFacets as SearchFacets_
import at.linuxio.predatarr.data.gen.SearchIn as SearchIn_
import at.linuxio.predatarr.data.gen.SearchPage as SearchPage_
import at.linuxio.predatarr.data.gen.SearchRelease as SearchRelease_
import at.linuxio.predatarr.data.gen.SearchStarted as SearchStarted_
import at.linuxio.predatarr.data.gen.SearchStatus as SearchStatus_
import at.linuxio.predatarr.data.gen.SendArr as SendArr_
import at.linuxio.predatarr.data.gen.SendClient as SendClient_
import at.linuxio.predatarr.data.gen.SendResult as SendResult_
import at.linuxio.predatarr.data.gen.SendTargets as SendTargets_
import at.linuxio.predatarr.data.gen.SendTestResult as SendTestResult_
import at.linuxio.predatarr.data.gen.SeriesIgnoreIn as SeriesIgnoreIn_
import at.linuxio.predatarr.data.gen.SeriesIgnoreOut as SeriesIgnoreOut_
import at.linuxio.predatarr.data.gen.SessionInfo as SessionInfo_
import at.linuxio.predatarr.data.gen.SetupChange as SetupChange_
import at.linuxio.predatarr.data.gen.SizeAnswer as SizeAnswer_
import at.linuxio.predatarr.data.gen.SkippedOut as SkippedOut_
import at.linuxio.predatarr.data.gen.SnapshotOut as SnapshotOut_
import at.linuxio.predatarr.data.gen.SnapshotSchedule as SnapshotSchedule_
import at.linuxio.predatarr.data.gen.SonarrDest as SonarrDest_
import at.linuxio.predatarr.data.gen.SonarrOptions as SonarrOptions_
import at.linuxio.predatarr.data.gen.SourceHealth as SourceHealth_
import at.linuxio.predatarr.data.gen.SourceOut as SourceOut_
import at.linuxio.predatarr.data.gen.SourcesHealth as SourcesHealth_
import at.linuxio.predatarr.data.gen.SourcesOut as SourcesOut_
import at.linuxio.predatarr.data.gen.StartCopy as StartCopy_
import at.linuxio.predatarr.data.gen.StartIn as StartIn_
import at.linuxio.predatarr.data.gen.StartNzbIn as StartNzbIn_
import at.linuxio.predatarr.data.gen.StatDay as StatDay_
import at.linuxio.predatarr.data.gen.StatsDayOut as StatsDayOut_
import at.linuxio.predatarr.data.gen.StatsOut as StatsOut_
import at.linuxio.predatarr.data.gen.Storage as Storage_
import at.linuxio.predatarr.data.gen.StorageGroup as StorageGroup_
import at.linuxio.predatarr.data.gen.StorageOut as StorageOut_
import at.linuxio.predatarr.data.gen.StorageTitle as StorageTitle_
import at.linuxio.predatarr.data.gen.Stored as Stored_
import at.linuxio.predatarr.data.gen.StreamAudio as StreamAudio_
import at.linuxio.predatarr.data.gen.StreamChapter as StreamChapter_
import at.linuxio.predatarr.data.gen.StreamChecked as StreamChecked_
import at.linuxio.predatarr.data.gen.StreamEntry as StreamEntry_
import at.linuxio.predatarr.data.gen.StreamFailure as StreamFailure_
import at.linuxio.predatarr.data.gen.StreamFile as StreamFile_
import at.linuxio.predatarr.data.gen.StreamFiles as StreamFiles_
import at.linuxio.predatarr.data.gen.StreamHealth as StreamHealth_
import at.linuxio.predatarr.data.gen.StreamInfo as StreamInfo_
import at.linuxio.predatarr.data.gen.StreamNzb as StreamNzb_
import at.linuxio.predatarr.data.gen.StreamPassword as StreamPassword_
import at.linuxio.predatarr.data.gen.StreamProgress as StreamProgress_
import at.linuxio.predatarr.data.gen.StreamProvider as StreamProvider_
import at.linuxio.predatarr.data.gen.StreamReady as StreamReady_
import at.linuxio.predatarr.data.gen.StreamRow as StreamRow_
import at.linuxio.predatarr.data.gen.StreamSettings as StreamSettings_
import at.linuxio.predatarr.data.gen.StreamStep as StreamStep_
import at.linuxio.predatarr.data.gen.StreamSubtitle as StreamSubtitle_
import at.linuxio.predatarr.data.gen.StreamWork as StreamWork_
import at.linuxio.predatarr.data.gen.StuckCause as StuckCause_
import at.linuxio.predatarr.data.gen.StuckOut as StuckOut_
import at.linuxio.predatarr.data.gen.StuckTitle as StuckTitle_
import at.linuxio.predatarr.data.gen.SubCategoryOut as SubCategoryOut_
import at.linuxio.predatarr.data.gen.SubCue as SubCue_
import at.linuxio.predatarr.data.gen.SubtitleFile as SubtitleFile_
import at.linuxio.predatarr.data.gen.SubtitleRule as SubtitleRule_
import at.linuxio.predatarr.data.gen.Suggestion as Suggestion_
import at.linuxio.predatarr.data.gen.SyncEntryOut as SyncEntryOut_
import at.linuxio.predatarr.data.gen.SyncPreview as SyncPreview_
import at.linuxio.predatarr.data.gen.SyncReport as SyncReport_
import at.linuxio.predatarr.data.gen.SyncResultOut as SyncResultOut_
import at.linuxio.predatarr.data.gen.SyncRun as SyncRun_
import at.linuxio.predatarr.data.gen.SyncSettingsIn as SyncSettingsIn_
import at.linuxio.predatarr.data.gen.SyncSettingsOut as SyncSettingsOut_
import at.linuxio.predatarr.data.gen.SystemStatus as SystemStatus_
import at.linuxio.predatarr.data.gen.TagFilter as TagFilter_
import at.linuxio.predatarr.data.gen.TagOut as TagOut_
import at.linuxio.predatarr.data.gen.TagRank as TagRank_
import at.linuxio.predatarr.data.gen.TagRule as TagRule_
import at.linuxio.predatarr.data.gen.TargetBudget as TargetBudget_
import at.linuxio.predatarr.data.gen.TargetDef as TargetDef_
import at.linuxio.predatarr.data.gen.TargetOut as TargetOut_
import at.linuxio.predatarr.data.gen.TargetOutcome as TargetOutcome_
import at.linuxio.predatarr.data.gen.TargetRef as TargetRef_
import at.linuxio.predatarr.data.gen.TestOut as TestOut_
import at.linuxio.predatarr.data.gen.TestResult as TestResult_
import at.linuxio.predatarr.data.gen.TimeToFix as TimeToFix_
import at.linuxio.predatarr.data.gen.TitleDetail as TitleDetail_
import at.linuxio.predatarr.data.gen.TitleItem as TitleItem_
import at.linuxio.predatarr.data.gen.TitleList as TitleList_
import at.linuxio.predatarr.data.gen.TitleYield as TitleYield_
import at.linuxio.predatarr.data.gen.TitleYieldRow as TitleYieldRow_
import at.linuxio.predatarr.data.gen.TitleYieldSettings as TitleYieldSettings_
import at.linuxio.predatarr.data.gen.Titles as Titles_
import at.linuxio.predatarr.data.gen.Trace as Trace_
import at.linuxio.predatarr.data.gen.TraceLine as TraceLine_
import at.linuxio.predatarr.data.gen.Track as Track_
import at.linuxio.predatarr.data.gen.TwoFactorConfirm as TwoFactorConfirm_
import at.linuxio.predatarr.data.gen.TwoFactorEnableRequest as TwoFactorEnableRequest_
import at.linuxio.predatarr.data.gen.TwoFactorSetup as TwoFactorSetup_
import at.linuxio.predatarr.data.gen.TwoFactorSetupRequest as TwoFactorSetupRequest_
import at.linuxio.predatarr.data.gen.TwoFactorStatus as TwoFactorStatus_
import at.linuxio.predatarr.data.gen.TypeDefault as TypeDefault_
import at.linuxio.predatarr.data.gen.Unsupported as Unsupported_
import at.linuxio.predatarr.data.gen.UpdateUser as UpdateUser_
import at.linuxio.predatarr.data.gen.UpgradeLoop as UpgradeLoop_
import at.linuxio.predatarr.data.gen.UploadIn as UploadIn_
import at.linuxio.predatarr.data.gen.UsageDay as UsageDay_
import at.linuxio.predatarr.data.gen.UsageOut as UsageOut_
import at.linuxio.predatarr.data.gen.UsenetStatus as UsenetStatus_
import at.linuxio.predatarr.data.gen.UserInfo as UserInfo_
import at.linuxio.predatarr.data.gen.WaiverIn as WaiverIn_
import at.linuxio.predatarr.data.gen.WaiverOut as WaiverOut_
import at.linuxio.predatarr.data.gen.WatchedIn as WatchedIn_
import at.linuxio.predatarr.data.gen.WebhookEntry as WebhookEntry_
import at.linuxio.predatarr.data.gen.WebhookIn as WebhookIn_
import at.linuxio.predatarr.data.gen.WebhookOut as WebhookOut_
import at.linuxio.predatarr.data.gen.WebhookPreview as WebhookPreview_
import at.linuxio.predatarr.data.gen.WebhookSyncOut as WebhookSyncOut_
import kotlinx.serialization.descriptors.SerialDescriptor

val generated: Map<String, SerialDescriptor> = mapOf(
    "AliasIn" to AliasIn_.serializer().descriptor,
    "AliasOut" to AliasOut_.serializer().descriptor,
    "Alternative" to Alternative_.serializer().descriptor,
    "AlternativeTrace" to AlternativeTrace_.serializer().descriptor,
    "AnotherIn" to AnotherIn_.serializer().descriptor,
    "AnotherOut" to AnotherOut_.serializer().descriptor,
    "Answer" to Answer_.serializer().descriptor,
    "AnswerCountsOut" to AnswerCountsOut_.serializer().descriptor,
    "AnswerGroupOut" to AnswerGroupOut_.serializer().descriptor,
    "AnswerHourOut" to AnswerHourOut_.serializer().descriptor,
    "AnswerKindOut" to AnswerKindOut_.serializer().descriptor,
    "AnswerOriginOut" to AnswerOriginOut_.serializer().descriptor,
    "AnswersOut" to AnswersOut_.serializer().descriptor,
    "ApiKeyInfo" to ApiKeyInfo_.serializer().descriptor,
    "ArrRequestOut" to ArrRequestOut_.serializer().descriptor,
    "Assignments" to Assignments_.serializer().descriptor,
    "AudioLanguageIn" to AudioLanguageIn_.serializer().descriptor,
    "AudioLanguageOut" to AudioLanguageOut_.serializer().descriptor,
    "AudioLanguageState" to AudioLanguageState_.serializer().descriptor,
    "AudioRule" to AudioRule_.serializer().descriptor,
    "AuditEntry" to AuditEntry_.serializer().descriptor,
    "BazarrOut" to BazarrOut_.serializer().descriptor,
    "BazarrPut" to BazarrPut_.serializer().descriptor,
    "BazarrTest" to BazarrTest_.serializer().descriptor,
    "BazarrTestResult" to BazarrTestResult_.serializer().descriptor,
    "BlockedGroup" to BlockedGroup_.serializer().descriptor,
    "BulkChecks" to BulkChecks_.serializer().descriptor,
    "BulkChecksResult" to BulkChecksResult_.serializer().descriptor,
    "BulkEdit" to BulkEdit_.serializer().descriptor,
    "CacheOut" to CacheOut_.serializer().descriptor,
    "CacheSettingsOut" to CacheSettingsOut_.serializer().descriptor,
    "CandidateDetail" to CandidateDetail_.serializer().descriptor,
    "CapsOut" to CapsOut_.serializer().descriptor,
    "CastIn" to CastIn_.serializer().descriptor,
    "CastLink" to CastLink_.serializer().descriptor,
    "CategoryOut" to CategoryOut_.serializer().descriptor,
    "ChanceOut" to ChanceOut_.serializer().descriptor,
    "ChannelOut" to ChannelOut_.serializer().descriptor,
    "ClaimCount" to ClaimCount_.serializer().descriptor,
    "ClaimOut" to ClaimOut_.serializer().descriptor,
    "ClaimSummaryOut" to ClaimSummaryOut_.serializer().descriptor,
    "ClauseTrace" to ClauseTrace_.serializer().descriptor,
    "ClientCreated" to ClientCreated_.serializer().descriptor,
    "ClientIn" to ClientIn_.serializer().descriptor,
    "ClientNote" to ClientNote_.serializer().descriptor,
    "ClientOut" to ClientOut_.serializer().descriptor,
    "CollectionPart" to CollectionPart_.serializer().descriptor,
    "CollectionPreset" to CollectionPreset_.serializer().descriptor,
    "CollectionsOut" to CollectionsOut_.serializer().descriptor,
    "ComplianceMark" to ComplianceMark_.serializer().descriptor,
    "ComplianceOut" to ComplianceOut_.serializer().descriptor,
    "CompliancePoint" to CompliancePoint_.serializer().descriptor,
    "ComplianceSeries" to ComplianceSeries_.serializer().descriptor,
    "ConnectionTest" to ConnectionTest_.serializer().descriptor,
    "ContinueItem" to ContinueItem_.serializer().descriptor,
    "Count" to Count_.serializer().descriptor,
    "CreateApiKey" to CreateApiKey_.serializer().descriptor,
    "CreateUser" to CreateUser_.serializer().descriptor,
    "CreatedApiKey" to CreatedApiKey_.serializer().descriptor,
    "DecisionOut" to DecisionOut_.serializer().descriptor,
    "DelayApply" to DelayApply_.serializer().descriptor,
    "DelayOut" to DelayOut_.serializer().descriptor,
    "DelayTag" to DelayTag_.serializer().descriptor,
    "DetachPart" to DetachPart_.serializer().descriptor,
    "DetachReport" to DetachReport_.serializer().descriptor,
    "DeviceCertificate" to DeviceCertificate_.serializer().descriptor,
    "DiscoveryActionResult" to DiscoveryActionResult_.serializer().descriptor,
    "DiscoveryActions" to DiscoveryActions_.serializer().descriptor,
    "DiscoveryCount" to DiscoveryCount_.serializer().descriptor,
    "DiscoveryPreviewSample" to DiscoveryPreviewSample_.serializer().descriptor,
    "DiscoverySettings" to DiscoverySettings_.serializer().descriptor,
    "DiscoveryStatus" to DiscoveryStatus_.serializer().descriptor,
    "Disk" to Disk_.serializer().descriptor,
    "DownloadClientOut" to DownloadClientOut_.serializer().descriptor,
    "DubLanguage" to DubLanguage_.serializer().descriptor,
    "DubMark" to DubMark_.serializer().descriptor,
    "DubReport" to DubReport_.serializer().descriptor,
    "DubScope" to DubScope_.serializer().descriptor,
    "EntryProgress" to EntryProgress_.serializer().descriptor,
    "EpisodeOffsetOut" to EpisodeOffsetOut_.serializer().descriptor,
    "EpubBlock" to EpubBlock_.serializer().descriptor,
    "EpubChapter" to EpubChapter_.serializer().descriptor,
    "EpubChapterRef" to EpubChapterRef_.serializer().descriptor,
    "EpubInfo" to EpubInfo_.serializer().descriptor,
    "EpubRun" to EpubRun_.serializer().descriptor,
    "ErrorCountOut" to ErrorCountOut_.serializer().descriptor,
    "Evidence" to Evidence_.serializer().descriptor,
    "Explanation" to Explanation_.serializer().descriptor,
    "ExternalSub" to ExternalSub_.serializer().descriptor,
    "ExtraFilesFix" to ExtraFilesFix_.serializer().descriptor,
    "ExtraFilesOut" to ExtraFilesOut_.serializer().descriptor,
    "FacetCount" to FacetCount_.serializer().descriptor,
    "FacetValue" to FacetValue_.serializer().descriptor,
    "Facets" to Facets_.serializer().descriptor,
    "FetchStatus" to FetchStatus_.serializer().descriptor,
    "Fields" to Fields_.serializer().descriptor,
    "FileEvidence" to FileEvidence_.serializer().descriptor,
    "FileFacts" to FileFacts_.serializer().descriptor,
    "FilmCollection" to FilmCollection_.serializer().descriptor,
    "FilterDay" to FilterDay_.serializer().descriptor,
    "FilterDiagCount" to FilterDiagCount_.serializer().descriptor,
    "FilterDiagFormatReport" to FilterDiagFormatReport_.serializer().descriptor,
    "FilterDiagProfileReport" to FilterDiagProfileReport_.serializer().descriptor,
    "FilterDiagReport" to FilterDiagReport_.serializer().descriptor,
    "FilterDiagSample" to FilterDiagSample_.serializer().descriptor,
    "FilterDiagSampleFormat" to FilterDiagSampleFormat_.serializer().descriptor,
    "FilterDiagSampleProfile" to FilterDiagSampleProfile_.serializer().descriptor,
    "FilterDiagTally" to FilterDiagTally_.serializer().descriptor,
    "FilterEngine" to FilterEngine_.serializer().descriptor,
    "FilterReport" to FilterReport_.serializer().descriptor,
    "FilterRules" to FilterRules_.serializer().descriptor,
    "FindingCounts" to FindingCounts_.serializer().descriptor,
    "ForecastCheck" to ForecastCheck_.serializer().descriptor,
    "ForecastEstimate" to ForecastEstimate_.serializer().descriptor,
    "ForecastHeld" to ForecastHeld_.serializer().descriptor,
    "ForecastOut" to ForecastOut_.serializer().descriptor,
    "ForecastScenario" to ForecastScenario_.serializer().descriptor,
    "FormatAnswer" to FormatAnswer_.serializer().descriptor,
    "FormatChange" to FormatChange_.serializer().descriptor,
    "FormatCounts" to FormatCounts_.serializer().descriptor,
    "FormatRow" to FormatRow_.serializer().descriptor,
    "FormatsApply" to FormatsApply_.serializer().descriptor,
    "FormatsOut" to FormatsOut_.serializer().descriptor,
    "GrabCheckOut" to GrabCheckOut_.serializer().descriptor,
    "GroupBlockList" to GroupBlockList_.serializer().descriptor,
    "GroupBlockOut" to GroupBlockOut_.serializer().descriptor,
    "GroupHunt" to GroupHunt_.serializer().descriptor,
    "Guide" to Guide_.serializer().descriptor,
    "GuideProvider" to GuideProvider_.serializer().descriptor,
    "GuideTier" to GuideTier_.serializer().descriptor,
    "Health" to Health_.serializer().descriptor,
    "HealthCheck" to HealthCheck_.serializer().descriptor,
    "HealthOut" to HealthOut_.serializer().descriptor,
    "HealthSummary" to HealthSummary_.serializer().descriptor,
    "HeldLibrary" to HeldLibrary_.serializer().descriptor,
    "HistoryDay" to HistoryDay_.serializer().descriptor,
    "HistoryOut" to HistoryOut_.serializer().descriptor,
    "HuntInfo" to HuntInfo_.serializer().descriptor,
    "HuntItem" to HuntItem_.serializer().descriptor,
    "HuntOut" to HuntOut_.serializer().descriptor,
    "HuntOutcome" to HuntOutcome_.serializer().descriptor,
    "HuntOverrides" to HuntOverrides_.serializer().descriptor,
    "HuntStatus" to HuntStatus_.serializer().descriptor,
    "IdName" to IdName_.serializer().descriptor,
    "ImageRelease" to ImageRelease_.serializer().descriptor,
    "ImageStateIn" to ImageStateIn_.serializer().descriptor,
    "ImagesOut" to ImagesOut_.serializer().descriptor,
    "ImportOut" to ImportOut_.serializer().descriptor,
    "ImportedTarget" to ImportedTarget_.serializer().descriptor,
    "IncExc" to IncExc_.serializer().descriptor,
    "IndexerBulk" to IndexerBulk_.serializer().descriptor,
    "IndexerBulkResult" to IndexerBulkResult_.serializer().descriptor,
    "IndexerIn" to IndexerIn_.serializer().descriptor,
    "IndexerLimitOut" to IndexerLimitOut_.serializer().descriptor,
    "IndexerLimitsOut" to IndexerLimitsOut_.serializer().descriptor,
    "IndexerOut" to IndexerOut_.serializer().descriptor,
    "IndexerOutcome" to IndexerOutcome_.serializer().descriptor,
    "IndexerOverlapOut" to IndexerOverlapOut_.serializer().descriptor,
    "IndexerProgress" to IndexerProgress_.serializer().descriptor,
    "IndexerStatsOut" to IndexerStatsOut_.serializer().descriptor,
    "IndexerTest" to IndexerTest_.serializer().descriptor,
    "IndexerTestResult" to IndexerTestResult_.serializer().descriptor,
    "InstanceCreate" to InstanceCreate_.serializer().descriptor,
    "InstanceFacet" to InstanceFacet_.serializer().descriptor,
    "InstanceForecast" to InstanceForecast_.serializer().descriptor,
    "InstancePatch" to InstancePatch_.serializer().descriptor,
    "InstanceSettings" to InstanceSettings_.serializer().descriptor,
    "Integrity" to Integrity_.serializer().descriptor,
    "Inventory" to Inventory_.serializer().descriptor,
    "InventoryIn" to InventoryIn_.serializer().descriptor,
    "InventoryItem" to InventoryItem_.serializer().descriptor,
    "ItemActions" to ItemActions_.serializer().descriptor,
    "ItemDetail" to ItemDetail_.serializer().descriptor,
    "ItemPage" to ItemPage_.serializer().descriptor,
    "ItemSummary" to ItemSummary_.serializer().descriptor,
    "JobOut" to JobOut_.serializer().descriptor,
    "KeptNzb" to KeptNzb_.serializer().descriptor,
    "KindStatsOut" to KindStatsOut_.serializer().descriptor,
    "KindTime" to KindTime_.serializer().descriptor,
    "LangTrace" to LangTrace_.serializer().descriptor,
    "LanguageInfo" to LanguageInfo_.serializer().descriptor,
    "LastRun" to LastRun_.serializer().descriptor,
    "LastSync" to LastSync_.serializer().descriptor,
    "LatencyOut" to LatencyOut_.serializer().descriptor,
    "LibraryEntry" to LibraryEntry_.serializer().descriptor,
    "LibraryFacets" to LibraryFacets_.serializer().descriptor,
    "LibraryFormats" to LibraryFormats_.serializer().descriptor,
    "LibraryPage" to LibraryPage_.serializer().descriptor,
    "LinkIn" to LinkIn_.serializer().descriptor,
    "LinkOut" to LinkOut_.serializer().descriptor,
    "ListStatus" to ListStatus_.serializer().descriptor,
    "ListedMoment" to ListedMoment_.serializer().descriptor,
    "LoadImagesIn" to LoadImagesIn_.serializer().descriptor,
    "LogEntry" to LogEntry_.serializer().descriptor,
    "LogLevel" to LogLevel_.serializer().descriptor,
    "LookupInstance" to LookupInstance_.serializer().descriptor,
    "LookupProblem" to LookupProblem_.serializer().descriptor,
    "LookupSearchIn" to LookupSearchIn_.serializer().descriptor,
    "LookupTitle" to LookupTitle_.serializer().descriptor,
    "LoopImport" to LoopImport_.serializer().descriptor,
    "MappingOut" to MappingOut_.serializer().descriptor,
    "Match" to Match_.serializer().descriptor,
    "MatchIn" to MatchIn_.serializer().descriptor,
    "MatchOut" to MatchOut_.serializer().descriptor,
    "Me" to Me_.serializer().descriptor,
    "MediaServerOut" to MediaServerOut_.serializer().descriptor,
    "MediaServerTest" to MediaServerTest_.serializer().descriptor,
    "Moment" to Moment_.serializer().descriptor,
    "MomentIn" to MomentIn_.serializer().descriptor,
    "MomentNote" to MomentNote_.serializer().descriptor,
    "MomentPlace" to MomentPlace_.serializer().descriptor,
    "MovieEvidence" to MovieEvidence_.serializer().descriptor,
    "MovieSuggestion" to MovieSuggestion_.serializer().descriptor,
    "NeededSecret" to NeededSecret_.serializer().descriptor,
    "NotifyTestResult" to NotifyTestResult_.serializer().descriptor,
    "NzbDeleteMany" to NzbDeleteMany_.serializer().descriptor,
    "NzbEntry" to NzbEntry_.serializer().descriptor,
    "NzbFolder" to NzbFolder_.serializer().descriptor,
    "NzbFolderCreate" to NzbFolderCreate_.serializer().descriptor,
    "NzbFolderIcon" to NzbFolderIcon_.serializer().descriptor,
    "NzbImageUpload" to NzbImageUpload_.serializer().descriptor,
    "NzbRename" to NzbRename_.serializer().descriptor,
    "NzbSuggestApply" to NzbSuggestApply_.serializer().descriptor,
    "NzbSuggestPreview" to NzbSuggestPreview_.serializer().descriptor,
    "NzbSuggestRequest" to NzbSuggestRequest_.serializer().descriptor,
    "NzbSuggestResult" to NzbSuggestResult_.serializer().descriptor,
    "NzbSuggestion" to NzbSuggestion_.serializer().descriptor,
    "OfflineCopy" to OfflineCopy_.serializer().descriptor,
    "OriginalLanguageIn" to OriginalLanguageIn_.serializer().descriptor,
    "OutcomeSummary" to OutcomeSummary_.serializer().descriptor,
    "OutcomesOut" to OutcomesOut_.serializer().descriptor,
    "OverlapOut" to OverlapOut_.serializer().descriptor,
    "OverlapWithOut" to OverlapWithOut_.serializer().descriptor,
    "ParsedRelease" to ParsedRelease_.serializer().descriptor,
    "Part" to Part_.serializer().descriptor,
    "PartialDate" to PartialDate_.serializer().descriptor,
    "PasskeyOut" to PasskeyOut_.serializer().descriptor,
    "PasskeyRename" to PasskeyRename_.serializer().descriptor,
    "PasswordChange" to PasswordChange_.serializer().descriptor,
    "PictureCue" to PictureCue_.serializer().descriptor,
    "PicturePlace" to PicturePlace_.serializer().descriptor,
    "PictureSegmentOut" to PictureSegmentOut_.serializer().descriptor,
    "PlannedAction" to PlannedAction_.serializer().descriptor,
    "Position" to Position_.serializer().descriptor,
    "PositionIn" to PositionIn_.serializer().descriptor,
    "PreflightReport" to PreflightReport_.serializer().descriptor,
    "PreflightRow" to PreflightRow_.serializer().descriptor,
    "PrequelAnswer" to PrequelAnswer_.serializer().descriptor,
    "PresetFile" to PresetFile_.serializer().descriptor,
    "PreviewChange" to PreviewChange_.serializer().descriptor,
    "PreviewFlip" to PreviewFlip_.serializer().descriptor,
    "PreviewOut" to PreviewOut_.serializer().descriptor,
    "PreviewRequest" to PreviewRequest_.serializer().descriptor,
    "PreviewSample" to PreviewSample_.serializer().descriptor,
    "Problem" to Problem_.serializer().descriptor,
    "ProfileAnswer" to ProfileAnswer_.serializer().descriptor,
    "ProfileChange" to ProfileChange_.serializer().descriptor,
    "ProfileFacet" to ProfileFacet_.serializer().descriptor,
    "PropersFix" to PropersFix_.serializer().descriptor,
    "PropersOut" to PropersOut_.serializer().descriptor,
    "ProviderOut" to ProviderOut_.serializer().descriptor,
    "ProviderStatus" to ProviderStatus_.serializer().descriptor,
    "ProxyKeyOut" to ProxyKeyOut_.serializer().descriptor,
    "ProxyKeyRotate" to ProxyKeyRotate_.serializer().descriptor,
    "ProxyKeyStatus" to ProxyKeyStatus_.serializer().descriptor,
    "ProxyOut" to ProxyOut_.serializer().descriptor,
    "ProxyTestResult" to ProxyTestResult_.serializer().descriptor,
    "PurgeIn" to PurgeIn_.serializer().descriptor,
    "PurgeOut" to PurgeOut_.serializer().descriptor,
    "QualityCount" to QualityCount_.serializer().descriptor,
    "QualityInfo" to QualityInfo_.serializer().descriptor,
    "QualityRule" to QualityRule_.serializer().descriptor,
    "QualityTrace" to QualityTrace_.serializer().descriptor,
    "QueueClientIn" to QueueClientIn_.serializer().descriptor,
    "QueueClientOut" to QueueClientOut_.serializer().descriptor,
    "QuotaIn" to QuotaIn_.serializer().descriptor,
    "QuotaStatus" to QuotaStatus_.serializer().descriptor,
    "RadarrDest" to RadarrDest_.serializer().descriptor,
    "RecoveryCodes" to RecoveryCodes_.serializer().descriptor,
    "RefreshIn" to RefreshIn_.serializer().descriptor,
    "RejectionCount" to RejectionCount_.serializer().descriptor,
    "ReleaseBrief" to ReleaseBrief_.serializer().descriptor,
    "ReleaseCheckOut" to ReleaseCheckOut_.serializer().descriptor,
    "ReleaseCheckState" to ReleaseCheckState_.serializer().descriptor,
    "ReleaseImage" to ReleaseImage_.serializer().descriptor,
    "ReleaseImages" to ReleaseImages_.serializer().descriptor,
    "ReleaseOut" to ReleaseOut_.serializer().descriptor,
    "ReleaseProfileAnswer" to ReleaseProfileAnswer_.serializer().descriptor,
    "ReleasesQuery" to ReleasesQuery_.serializer().descriptor,
    "Removal" to Removal_.serializer().descriptor,
    "RenameOut" to RenameOut_.serializer().descriptor,
    "ReplaceIn" to ReplaceIn_.serializer().descriptor,
    "ReplacementCandidate" to ReplacementCandidate_.serializer().descriptor,
    "ReplacementsIn" to ReplacementsIn_.serializer().descriptor,
    "ReportedOut" to ReportedOut_.serializer().descriptor,
    "RequestOut" to RequestOut_.serializer().descriptor,
    "RequestsOut" to RequestsOut_.serializer().descriptor,
    "ResetExhaustedResult" to ResetExhaustedResult_.serializer().descriptor,
    "RestoreReport" to RestoreReport_.serializer().descriptor,
    "Retention" to Retention_.serializer().descriptor,
    "RetentionOut" to RetentionOut_.serializer().descriptor,
    "RowCheck" to RowCheck_.serializer().descriptor,
    "RuleDef" to RuleDef_.serializer().descriptor,
    "RuleIn" to RuleIn_.serializer().descriptor,
    "RuleOut" to RuleOut_.serializer().descriptor,
    "RulePreview" to RulePreview_.serializer().descriptor,
    "RulePreviewIn" to RulePreviewIn_.serializer().descriptor,
    "Run" to Run_.serializer().descriptor,
    "RunReport" to RunReport_.serializer().descriptor,
    "SaveView" to SaveView_.serializer().descriptor,
    "SavedSubtitles" to SavedSubtitles_.serializer().descriptor,
    "SavedView" to SavedView_.serializer().descriptor,
    "Schedule" to Schedule_.serializer().descriptor,
    "SearchCopy" to SearchCopy_.serializer().descriptor,
    "SearchFacets" to SearchFacets_.serializer().descriptor,
    "SearchIn" to SearchIn_.serializer().descriptor,
    "SearchPage" to SearchPage_.serializer().descriptor,
    "SearchRelease" to SearchRelease_.serializer().descriptor,
    "SearchStarted" to SearchStarted_.serializer().descriptor,
    "SearchStatus" to SearchStatus_.serializer().descriptor,
    "SendArr" to SendArr_.serializer().descriptor,
    "SendClient" to SendClient_.serializer().descriptor,
    "SendResult" to SendResult_.serializer().descriptor,
    "SendTargets" to SendTargets_.serializer().descriptor,
    "SendTestResult" to SendTestResult_.serializer().descriptor,
    "SeriesIgnoreIn" to SeriesIgnoreIn_.serializer().descriptor,
    "SeriesIgnoreOut" to SeriesIgnoreOut_.serializer().descriptor,
    "SessionInfo" to SessionInfo_.serializer().descriptor,
    "SetupChange" to SetupChange_.serializer().descriptor,
    "SizeAnswer" to SizeAnswer_.serializer().descriptor,
    "SkippedOut" to SkippedOut_.serializer().descriptor,
    "SnapshotOut" to SnapshotOut_.serializer().descriptor,
    "SnapshotSchedule" to SnapshotSchedule_.serializer().descriptor,
    "SonarrDest" to SonarrDest_.serializer().descriptor,
    "SonarrOptions" to SonarrOptions_.serializer().descriptor,
    "SourceHealth" to SourceHealth_.serializer().descriptor,
    "SourceOut" to SourceOut_.serializer().descriptor,
    "SourcesHealth" to SourcesHealth_.serializer().descriptor,
    "SourcesOut" to SourcesOut_.serializer().descriptor,
    "StartCopy" to StartCopy_.serializer().descriptor,
    "StartIn" to StartIn_.serializer().descriptor,
    "StartNzbIn" to StartNzbIn_.serializer().descriptor,
    "StatDay" to StatDay_.serializer().descriptor,
    "StatsDayOut" to StatsDayOut_.serializer().descriptor,
    "StatsOut" to StatsOut_.serializer().descriptor,
    "Storage" to Storage_.serializer().descriptor,
    "StorageGroup" to StorageGroup_.serializer().descriptor,
    "StorageOut" to StorageOut_.serializer().descriptor,
    "StorageTitle" to StorageTitle_.serializer().descriptor,
    "Stored" to Stored_.serializer().descriptor,
    "StreamAudio" to StreamAudio_.serializer().descriptor,
    "StreamChapter" to StreamChapter_.serializer().descriptor,
    "StreamChecked" to StreamChecked_.serializer().descriptor,
    "StreamEntry" to StreamEntry_.serializer().descriptor,
    "StreamFailure" to StreamFailure_.serializer().descriptor,
    "StreamFile" to StreamFile_.serializer().descriptor,
    "StreamFiles" to StreamFiles_.serializer().descriptor,
    "StreamHealth" to StreamHealth_.serializer().descriptor,
    "StreamInfo" to StreamInfo_.serializer().descriptor,
    "StreamNzb" to StreamNzb_.serializer().descriptor,
    "StreamPassword" to StreamPassword_.serializer().descriptor,
    "StreamProgress" to StreamProgress_.serializer().descriptor,
    "StreamProvider" to StreamProvider_.serializer().descriptor,
    "StreamReady" to StreamReady_.serializer().descriptor,
    "StreamRow" to StreamRow_.serializer().descriptor,
    "StreamSettings" to StreamSettings_.serializer().descriptor,
    "StreamStep" to StreamStep_.serializer().descriptor,
    "StreamSubtitle" to StreamSubtitle_.serializer().descriptor,
    "StreamWork" to StreamWork_.serializer().descriptor,
    "StuckCause" to StuckCause_.serializer().descriptor,
    "StuckOut" to StuckOut_.serializer().descriptor,
    "StuckTitle" to StuckTitle_.serializer().descriptor,
    "SubCategoryOut" to SubCategoryOut_.serializer().descriptor,
    "SubCue" to SubCue_.serializer().descriptor,
    "SubtitleFile" to SubtitleFile_.serializer().descriptor,
    "SubtitleRule" to SubtitleRule_.serializer().descriptor,
    "Suggestion" to Suggestion_.serializer().descriptor,
    "SyncEntryOut" to SyncEntryOut_.serializer().descriptor,
    "SyncPreview" to SyncPreview_.serializer().descriptor,
    "SyncReport" to SyncReport_.serializer().descriptor,
    "SyncResultOut" to SyncResultOut_.serializer().descriptor,
    "SyncRun" to SyncRun_.serializer().descriptor,
    "SyncSettingsIn" to SyncSettingsIn_.serializer().descriptor,
    "SyncSettingsOut" to SyncSettingsOut_.serializer().descriptor,
    "SystemStatus" to SystemStatus_.serializer().descriptor,
    "TagFilter" to TagFilter_.serializer().descriptor,
    "TagOut" to TagOut_.serializer().descriptor,
    "TagRank" to TagRank_.serializer().descriptor,
    "TagRule" to TagRule_.serializer().descriptor,
    "TargetBudget" to TargetBudget_.serializer().descriptor,
    "TargetDef" to TargetDef_.serializer().descriptor,
    "TargetOut" to TargetOut_.serializer().descriptor,
    "TargetOutcome" to TargetOutcome_.serializer().descriptor,
    "TargetRef" to TargetRef_.serializer().descriptor,
    "TestOut" to TestOut_.serializer().descriptor,
    "TestResult" to TestResult_.serializer().descriptor,
    "TimeToFix" to TimeToFix_.serializer().descriptor,
    "TitleDetail" to TitleDetail_.serializer().descriptor,
    "TitleItem" to TitleItem_.serializer().descriptor,
    "TitleList" to TitleList_.serializer().descriptor,
    "TitleYield" to TitleYield_.serializer().descriptor,
    "TitleYieldRow" to TitleYieldRow_.serializer().descriptor,
    "TitleYieldSettings" to TitleYieldSettings_.serializer().descriptor,
    "Titles" to Titles_.serializer().descriptor,
    "Trace" to Trace_.serializer().descriptor,
    "TraceLine" to TraceLine_.serializer().descriptor,
    "Track" to Track_.serializer().descriptor,
    "TwoFactorConfirm" to TwoFactorConfirm_.serializer().descriptor,
    "TwoFactorEnableRequest" to TwoFactorEnableRequest_.serializer().descriptor,
    "TwoFactorSetup" to TwoFactorSetup_.serializer().descriptor,
    "TwoFactorSetupRequest" to TwoFactorSetupRequest_.serializer().descriptor,
    "TwoFactorStatus" to TwoFactorStatus_.serializer().descriptor,
    "TypeDefault" to TypeDefault_.serializer().descriptor,
    "Unsupported" to Unsupported_.serializer().descriptor,
    "UpdateUser" to UpdateUser_.serializer().descriptor,
    "UpgradeLoop" to UpgradeLoop_.serializer().descriptor,
    "UploadIn" to UploadIn_.serializer().descriptor,
    "UsageDay" to UsageDay_.serializer().descriptor,
    "UsageOut" to UsageOut_.serializer().descriptor,
    "UsenetStatus" to UsenetStatus_.serializer().descriptor,
    "UserInfo" to UserInfo_.serializer().descriptor,
    "WaiverIn" to WaiverIn_.serializer().descriptor,
    "WaiverOut" to WaiverOut_.serializer().descriptor,
    "WatchedIn" to WatchedIn_.serializer().descriptor,
    "WebhookEntry" to WebhookEntry_.serializer().descriptor,
    "WebhookIn" to WebhookIn_.serializer().descriptor,
    "WebhookOut" to WebhookOut_.serializer().descriptor,
    "WebhookPreview" to WebhookPreview_.serializer().descriptor,
    "WebhookSyncOut" to WebhookSyncOut_.serializer().descriptor,
)
