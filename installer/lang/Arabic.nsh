; Kairos: the words of NSIS's own file, put into correct spelling.
;Language: Arabic (1025)
;Translation by asdfuae@msn.com
;updated by Rami Kattan

!insertmacro LANGFILE "Arabic" = "العربية" "Al-Arabiyyah"

!ifdef MUI_WELCOMEPAGE
  ${LangFileString} MUI_TEXT_WELCOME_INFO_TITLE "مرحبا بك في مرشد إعداد $(^NameDA)"
  ${LangFileString} MUI_TEXT_WELCOME_INFO_TEXT "سيساعدك هذا المرشد في تثبيت $(^NameDA) على جهازك.$\r$\n$\r$\n$_CLICK"
!endif

!ifdef MUI_UNWELCOMEPAGE
  ${LangFileString} MUI_UNTEXT_WELCOME_INFO_TITLE "مرحبا بك في مرشد إزالة $(^NameDA) "
  ${LangFileString} MUI_UNTEXT_WELCOME_INFO_TEXT "هذا المرشد سيرشدك أثناء إزالة $(^NameDA).$\r$\n$\r$\n قبل البدء بالإزالة، يرجى التأكد من أن $(^NameDA) غير شغال.$\r$\n$\r$\n$_CLICK"
!endif

!ifdef MUI_LICENSEPAGE
  ${LangFileString} MUI_TEXT_LICENSE_TITLE "اتفاقية‏ الترخيص"
  ${LangFileString} MUI_TEXT_LICENSE_SUBTITLE "الرجاء مراجعة اتفاقية‏ الترخيص قبل تثبيت $(^NameDA)."
  ${LangFileString} MUI_INNERTEXT_LICENSE_BOTTOM "عند الموافقة على شروط الاتفاقية‏، اضغط أوافق للمتابعة. يجب الموافقة على الاتفاقية‏ لتثبيت $(^NameDA)."
  ${LangFileString} MUI_INNERTEXT_LICENSE_BOTTOM_CHECKBOX "عند الموافقة على شروط الاتفاقية‏، علم مربع العلامة التالي. يجب الموافقة على الاتفاقية‏ لتثبيت $(^NameDA). $_CLICK"
  ${LangFileString} MUI_INNERTEXT_LICENSE_BOTTOM_RADIOBUTTONS "عند الموافقة على شروط الاتفاقية، اختر الخيار الأول من التالي. يجب الموافقة على الاتفاقية لتثبيت $(^NameDA). $_CLICK"
!endif

!ifdef MUI_UNLICENSEPAGE
  ${LangFileString} MUI_UNTEXT_LICENSE_TITLE "اتفاقية الترخيص"
  ${LangFileString} MUI_UNTEXT_LICENSE_SUBTITLE "الرجاء مراجعة شروط الترخيص قبل إزالة $(^NameDA)."
  ${LangFileString} MUI_UNINNERTEXT_LICENSE_BOTTOM "عند الموافقة على شروط الاتفاقية، اضغط على موافق. يجب الموافقة على الاتفاقية لإزالة $(^NameDA)."
  ${LangFileString} MUI_UNINNERTEXT_LICENSE_BOTTOM_CHECKBOX "عند الموافقة على شروط الاتفاقية، علم المربع العلامة التالي. يجب الموافقة على الاتفاقية لإزالة $(^NameDA). $_CLICK"
  ${LangFileString} MUI_UNINNERTEXT_LICENSE_BOTTOM_RADIOBUTTONS "عند الموافقة على شروط الاتفاقية، اختر الخيار الأول من التالي. يجب الموافقة على الاتفاقية لإزالة $(^NameDA). $_CLICK"
!endif

!ifdef MUI_LICENSEPAGE | MUI_UNLICENSEPAGE
  ${LangFileString} MUI_INNERTEXT_LICENSE_TOP "اضغط مفتاح صفحة للأسفل لرؤية باقي الاتفاقية"
!endif

!ifdef MUI_COMPONENTSPAGE
  ${LangFileString} MUI_TEXT_COMPONENTS_TITLE "اختر المكونات"
  ${LangFileString} MUI_TEXT_COMPONENTS_SUBTITLE "اختر ميزات $(^NameDA) المراد تثبيتها."
!endif

!ifdef MUI_UNCOMPONENTSPAGE
  ${LangFileString} MUI_UNTEXT_COMPONENTS_TITLE "اختر المكونات"
  ${LangFileString} MUI_UNTEXT_COMPONENTS_SUBTITLE "اختر ميزات $(^NameDA) المراد إزالتها."
!endif

!ifdef MUI_COMPONENTSPAGE | MUI_UNCOMPONENTSPAGE
  ${LangFileString} MUI_INNERTEXT_COMPONENTS_DESCRIPTION_TITLE "الوصف"
  !ifndef NSIS_CONFIG_COMPONENTPAGE_ALTERNATIVE
    ${LangFileString} MUI_INNERTEXT_COMPONENTS_DESCRIPTION_INFO "أشر بالفأرة فوق أحد المكونات لرؤية الوصف"
  !else
    #FIXME:MUI_INNERTEXT_COMPONENTS_DESCRIPTION_INFO
  !endif
!endif

!ifdef MUI_DIRECTORYPAGE
  ${LangFileString} MUI_TEXT_DIRECTORY_TITLE "اختر موقع التثبيت"
  ${LangFileString} MUI_TEXT_DIRECTORY_SUBTITLE "اختر المجلد المراد تثبيت $(^NameDA) فيه."
!endif

!ifdef MUI_UNDIRECTORYPAGE
  ${LangFileString} MUI_UNTEXT_DIRECTORY_TITLE "اختر موقع المزيل"
  ${LangFileString} MUI_UNTEXT_DIRECTORY_SUBTITLE "اختر المجلد الذي سيزال منه $(^NameDA)."
!endif

!ifdef MUI_INSTFILESPAGE
  ${LangFileString} MUI_TEXT_INSTALLING_TITLE "تثبيت"
  ${LangFileString} MUI_TEXT_INSTALLING_SUBTITLE "الرجاء الانتظار أثناء تثبيت $(^NameDA)."
  ${LangFileString} MUI_TEXT_FINISH_TITLE "انتهى التثبيت"
  ${LangFileString} MUI_TEXT_FINISH_SUBTITLE "انتهت عملية التثبيت بنجاح."
  ${LangFileString} MUI_TEXT_ABORT_TITLE "إلغاء التثبيت"
  ${LangFileString} MUI_TEXT_ABORT_SUBTITLE "لم ينته التثبيت بنجاح."
!endif

!ifdef MUI_UNINSTFILESPAGE
  ${LangFileString} MUI_UNTEXT_UNINSTALLING_TITLE "إزالة"
  ${LangFileString} MUI_UNTEXT_UNINSTALLING_SUBTITLE "الرجاء الانتظار أثناء إزالة $(^NameDA)."
  ${LangFileString} MUI_UNTEXT_FINISH_TITLE "انتهى"
  ${LangFileString} MUI_UNTEXT_FINISH_SUBTITLE "انتهت عملية الإزالة بنجاح."
  ${LangFileString} MUI_UNTEXT_ABORT_TITLE "إلغاء الإزالة"
  ${LangFileString} MUI_UNTEXT_ABORT_SUBTITLE "لم تنته الإزالة بنجاح."
!endif

!ifdef MUI_FINISHPAGE
  ${LangFileString} MUI_TEXT_FINISH_INFO_TITLE "إنهاء مرشد إعداد $(^NameDA)"
  ${LangFileString} MUI_TEXT_FINISH_INFO_TEXT "تم تثبيت $(^NameDA) على جهازك.$\r$\n$\r$\nاضغط إنهاء لإغلاق مرشد الإعداد."
  ${LangFileString} MUI_TEXT_FINISH_INFO_REBOOT "يجب إعادة تشغيل الجهاز لإنهاء تثبيت $(^NameDA). هل تريد إعادة التشغيل الآن؟"
!endif

!ifdef MUI_UNFINISHPAGE
  ${LangFileString} MUI_UNTEXT_FINISH_INFO_TITLE "إنهاء مرشد إزالة $(^NameDA)"
  ${LangFileString} MUI_UNTEXT_FINISH_INFO_TEXT "تمت إزالة $(^NameDA) من جهازك.$\r$\n$\r$\n اضغط إنهاء لإغلاق المرشد."
  ${LangFileString} MUI_UNTEXT_FINISH_INFO_REBOOT "يجب إعادة تشغيل الجهاز لإنهاء إزالة $(^NameDA). هل تريد إعادة التشغيل الآن؟"
!endif

!ifdef MUI_FINISHPAGE | MUI_UNFINISHPAGE
  ${LangFileString} MUI_TEXT_FINISH_REBOOTNOW "أعد التشغيل الآن"
  ${LangFileString} MUI_TEXT_FINISH_REBOOTLATER "أرغب في إعادة تشغيل الجهاز في وقت لاحق"
  ${LangFileString} MUI_TEXT_FINISH_RUN "&تشغيل $(^NameDA)"
  ${LangFileString} MUI_TEXT_FINISH_SHOWREADME "اعرض& أقرأني"
  ${LangFileString} MUI_BUTTONTEXT_FINISH "&إنهاء"  
!endif

!ifdef MUI_STARTMENUPAGE
  ${LangFileString} MUI_TEXT_STARTMENU_TITLE "اختر مجلد قائمة ابدأ"
  ${LangFileString} MUI_TEXT_STARTMENU_SUBTITLE "اختر مجلد قائمة ابدأ لاختصارات $(^NameDA)."
  ${LangFileString} MUI_INNERTEXT_STARTMENU_TOP "اختر المجلد في قائمة ابدأ الذي ستنشأ فيه اختصارات البرنامج. يمكن أيضا كتابة اسم لإنشاء مجلد جديد."
  ${LangFileString} MUI_INNERTEXT_STARTMENU_CHECKBOX "لا تنشئ اختصارات"
!endif

!ifdef MUI_UNCONFIRMPAGE
  ${LangFileString} MUI_UNTEXT_CONFIRM_TITLE "إزالة $(^NameDA)"
  ${LangFileString} MUI_UNTEXT_CONFIRM_SUBTITLE "إزالة $(^NameDA) من الجهاز."
!endif

!ifdef MUI_ABORTWARNING
  ${LangFileString} MUI_TEXT_ABORTWARNING "هل تريد إلغاء تثبيت $(^Name)؟ لم يكتمل بعد."
!endif

!ifdef MUI_UNABORTWARNING
  ${LangFileString} MUI_UNTEXT_ABORTWARNING "هل أنت متأكد من أنك الخروج من مزيل $(^Name)؟"
!endif

!ifdef MULTIUSER_INSTALLMODEPAGE
  ${LangFileString} MULTIUSER_TEXT_INSTALLMODE_TITLE "اختر المستخدمين"
  ${LangFileString} MULTIUSER_TEXT_INSTALLMODE_SUBTITLE "حدد لمن من المستخدمين تريد تثبيت $(^NameDA)."
  ${LangFileString} MULTIUSER_INNERTEXT_INSTALLMODE_TOP "حدد لمن تريد تركيب $(^NameDA) لنفسك فقط أم لجميع مستخدمي الحاسب. $(^ClickNext)"
  ${LangFileString} MULTIUSER_INNERTEXT_INSTALLMODE_ALLUSERS "تركيب لجميع مستخدمي هذا الحاسب"
  ${LangFileString} MULTIUSER_INNERTEXT_INSTALLMODE_CURRENTUSER "تركيب لي فقط"
!endif
