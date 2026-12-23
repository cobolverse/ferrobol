       IDENTIFICATION DIVISION.
       PROGRAM-ID. CALLLIT.
      * CALL ... USING with literal arguments: alphanumeric, numeric and
      * hex literals, under BY REFERENCE (the default), BY CONTENT and
      * BY VALUE. A literal is always passed by content.
       DATA DIVISION.
       WORKING-STORAGE SECTION.
       01 OUT-S PIC X(12).
       01 OUT-N PIC S9(5)V99.
       01 I     PIC 9.
       PROCEDURE DIVISION.
       MAIN.
           CALL 'GREET' USING "world" OUT-S
           DISPLAY "[" OUT-S "]"
           CALL 'GREET' USING BY CONTENT 'COBOL programmer'
                                BY REFERENCE OUT-S
           DISPLAY "[" OUT-S "]"
           CALL 'TWICE' USING 21 OUT-N
           DISPLAY OUT-N
           CALL 'TWICE' USING BY VALUE -3.25
                                BY REFERENCE OUT-N
           DISPLAY OUT-N
           CALL 'GREET' USING X'414243' OUT-S
           DISPLAY "[" OUT-S "]"
      * the callee changes its parameter; the literal stays the same
           PERFORM 2 TIMES
               CALL 'BUMP' USING 5 OUT-N
               DISPLAY OUT-N
           END-PERFORM
           STOP RUN.

       IDENTIFICATION DIVISION.
       PROGRAM-ID. GREET.
       DATA DIVISION.
       LINKAGE SECTION.
       01 WHO    PIC X(8).
       01 RESULT PIC X(12).
       PROCEDURE DIVISION USING WHO RESULT.
           STRING "Hi " DELIMITED BY SIZE
                  WHO DELIMITED BY SPACE
                  INTO RESULT
           GOBACK.

       IDENTIFICATION DIVISION.
       PROGRAM-ID. TWICE.
       DATA DIVISION.
       LINKAGE SECTION.
       01 N   PIC S9(3)V99.
       01 RES PIC S9(5)V99.
       PROCEDURE DIVISION USING N RES.
           COMPUTE RES = N * 2
           GOBACK.

       IDENTIFICATION DIVISION.
       PROGRAM-ID. BUMP.
       DATA DIVISION.
       LINKAGE SECTION.
       01 N   PIC 9(3).
       01 RES PIC S9(5)V99.
       PROCEDURE DIVISION USING N RES.
           ADD 1 TO N
           MOVE N TO RES
           GOBACK.
